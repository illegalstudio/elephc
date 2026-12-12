//! Purpose:
//! Emits the `__rt_new_by_name` runtime helper that allocates an instance
//! of a class identified by a string name (Phase 10 step 2). The lookup
//! consults the `_classes_by_name` data table emitted by
//! `crate::codegen_support::runtime::data::user::emit_classes_by_name_table`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::objects`.
//! - `crate::codegen::lower_inst::objects` for
//!   `new $variable()` expressions.
//!
//! Key details:
//! - Each `_classes_by_name` entry is 32 bytes: name_ptr (8) + name_len
//!   (8) + class_id (8) + obj_size (8). A linear scan compares lengths
//!   first, then delegates to `__rt_strcasecmp` for PHP-style class lookup.
//! - On match: allocates obj_size bytes through `__rt_heap_alloc`, stamps
//!   the uniform heap-kind word (heap kind 4 = object) ahead of the
//!   payload, writes the class id at offset 0, and zeroes the property
//!   region so later property-store paths see clean memory.
//! - A class whose layout reserves a dynamic-property tail
//!   (`_class_object_dynamic_prop_flags`, which includes `stdClass`) gets its
//!   empty hash allocated before the property-default thunk runs, exactly as
//!   `new C` does, so an instance built by name is never missing the storage
//!   every instance of that class carries.
//! - On miss: returns 0 (null), which EIR object lowering boxes as PHP
//!   null (`gettype()` reports "NULL").

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Hydration and reflection receive registered cells after defaults and before the return.
    #[test]
    fn native_by_name_sources_register_after_property_initialization_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_new_by_name(&mut emitter, true);
            let assembly = emitter.output();
            let label = if target.arch == Arch::X86_64 { "__rt_nbn_return_allocated_x86:" }
                else { "__rt_nbn_return_allocated:" };
            let (initialized, returning) = assembly.split_once(label).unwrap();
            assert!(initialized.contains("_class_propinit_ptrs"), "{name}");
            assert!(returning.find("__rt_reference_sources_bind_object").unwrap()
                < returning.find("ret").unwrap(), "{name}: bind before exposing the hydrated object");
            let mut emitter = Emitter::new(target);
            emit_new_by_name(&mut emitter, false);
            assert!(!emitter.output().contains("__rt_reference_sources_bind_object"), "{name}");
        }
    }

    /// An object built by name publishes its dynamic-property hash before property defaults run.
    #[test]
    fn native_by_name_allocates_the_dynamic_property_hash_before_defaults_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_new_by_name(&mut emitter, false);
            let assembly = emitter.output();
            let label = if target.arch == Arch::X86_64 { "__rt_nbn_no_dyn_hash_x86:" } else { "__rt_nbn_no_dyn_hash:" };
            let (tail, defaults) = assembly.split_once(label).unwrap();
            assert!(tail.contains("_class_object_dynamic_prop_flags"), "{name}");
            assert!(tail.contains("__rt_hash_new"), "{name}");
            assert!(tail.contains("_class_object_payload_sizes"), "{name}");
            assert!(defaults.contains("_class_propinit_ptrs"), "{name}: hash precedes defaults");
        }
    }
}


/// new_by_name: instantiate a class by its textual name.
/// Input:  AArch64 x1 = name pointer, x2 = name length
///         x86_64  rax = name pointer, rdx = name length
/// Output: object pointer, or 0 when no class with that name is known.
pub fn emit_new_by_name(emitter: &mut Emitter, native_validation: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_new_by_name_linux_x86_64(emitter, native_validation);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: new_by_name ---");
    emitter.label_global("__rt_new_by_name");

    // Frame (64 bytes): [0..16) saved x29/x30, [16) name_ptr, [24) name_len,
    //   [32) matched class_id, [40) matched obj_size, [48) entry cursor,
    //   [56) entry index saved across __rt_strcasecmp.
    emitter.instruction("sub sp, sp, #64");                                     // helper frame
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("str x1, [sp, #16]");                                   // save the name pointer
    emitter.instruction("str x2, [sp, #24]");                                   // save the name length

    // -- load the lookup-table cursor + bound --
    abi::emit_symbol_address(emitter, "x9", "_classes_by_name_count");
    emitter.instruction("ldr x9, [x9]");                                        // x9 = entry count
    emitter.instruction("cbz x9, __rt_nbn_miss");                               // empty registry → no match
    abi::emit_symbol_address(emitter, "x10", "_classes_by_name");
    emitter.instruction("str x10, [sp, #48]");                                  // initialise the entry cursor
    emitter.instruction("mov x11, #0");                                         // entry index

    emitter.label("__rt_nbn_loop");
    emitter.instruction("cmp x11, x9");                                         // scanned every registered class?
    emitter.instruction("b.ge __rt_nbn_miss");                                  // exhausted the table without a match
    emitter.instruction("ldr x10, [sp, #48]");                                  // reload the entry cursor
    emitter.instruction("ldr x13, [x10, #8]");                                  // stored name length
    emitter.instruction("ldr x2, [sp, #24]");                                   // reload the input name length
    emitter.instruction("cmp x13, x2");                                         // length mismatch → skip
    emitter.instruction("b.ne __rt_nbn_skip");                                  // skip this class when the name lengths differ
    emitter.instruction("str x11, [sp, #56]");                                  // save the entry index across the string helper
    emitter.instruction("ldr x1, [sp, #16]");                                   // reload the input name pointer
    emitter.instruction("ldr x2, [sp, #24]");                                   // reload the input name length
    emitter.instruction("ldr x3, [x10]");                                       // stored class-name pointer
    emitter.instruction("mov x4, x13");                                         // stored class-name length
    emitter.instruction("bl __rt_strcasecmp");                                  // compare class names case-insensitively
    emitter.instruction("ldr x11, [sp, #56]");                                  // restore the entry index after the string helper
    emitter.instruction("cmp x0, #0");                                          // did the class names match case-insensitively?
    emitter.instruction("b.eq __rt_nbn_match");                                 // full match: allocate the object
    emitter.instruction("b __rt_nbn_skip");                                     // mismatch: try the next entry

    emitter.label("__rt_nbn_skip");
    emitter.instruction("ldr x10, [sp, #48]");                                  // reload the entry cursor
    emitter.instruction("add x10, x10, #32");                                   // advance to the next 32-byte entry
    emitter.instruction("str x10, [sp, #48]");                                  // persist the cursor
    emitter.instruction("add x11, x11, #1");                                    // advance the entry index
    abi::emit_symbol_address(emitter, "x9", "_classes_by_name_count");
    emitter.instruction("ldr x9, [x9]");                                        // reload the count (lost across the table walk)
    emitter.instruction("b __rt_nbn_loop");                                     // continue scanning

    emitter.label("__rt_nbn_match");
    emitter.instruction("ldr x10, [sp, #48]");                                  // reload the matched entry cursor
    emitter.instruction("ldr x12, [x10, #16]");                                 // class_id
    emitter.instruction("ldr x13, [x10, #24]");                                 // obj_size
    emitter.instruction("str x12, [sp, #32]");                                  // save class_id across the heap call
    emitter.instruction("str x13, [sp, #40]");                                  // save obj_size across the heap call
    abi::emit_symbol_address(emitter, "x10", "_class_initcheck_ptrs");
    emitter.instruction("ldr x10, [x10, x12, lsl #3]");                         // preallocation default-error thunk
    emitter.instruction("cbz x10, __rt_nbn_initcheck_ok");                      // valid defaults need no early check
    emitter.instruction("mov x0, #0");                                          // invalid thunk never uses a this operand
    emitter.instruction("blr x10");                                             // raise the EIR default error before allocating
    emitter.label("__rt_nbn_initcheck_ok");
    emit_runtime_managed_match_aarch64(emitter);

    // -- allocate the object payload --
    emitter.label("__rt_nbn_generic_alloc");
    emitter.instruction("mov x0, x13");                                         // allocation size
    emitter.instruction("bl __rt_heap_alloc");                                  // x0 = object pointer
    emitter.instruction("mov x9, #4");                                          // heap kind 4 = object instance
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp the uniform heap header
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the new object to its PHP object handle
    emitter.instruction("ldr x12, [sp, #32]");                                  // reload class_id
    emitter.instruction("str x12, [x0]");                                       // class_id at offset 0

    // -- zero the property region [obj+8 .. obj+obj_size) --
    emitter.instruction("ldr x13, [sp, #40]");                                  // obj_size
    emitter.instruction("mov x14, #8");                                         // start past the class_id header
    emitter.label("__rt_nbn_zero");
    emitter.instruction("cmp x14, x13");                                        // every byte zeroed?
    emitter.instruction("b.ge __rt_nbn_done");                                  // property region cleared
    emitter.instruction("str xzr, [x0, x14]");                                  // 8-byte zero store
    emitter.instruction("add x14, x14, #8");                                    // advance the zero cursor
    emitter.instruction("b __rt_nbn_zero");                                     // continue zeroing

    emitter.label("__rt_nbn_done");
    // -- a class with a dynamic-property tail gets its empty hash now, exactly as `new C` does --
    emitter.instruction("ldr x12, [sp, #32]");                                  // reload the matched class_id
    abi::emit_symbol_address(emitter, "x10", "_class_object_dynamic_prop_flags");
    emitter.instruction("ldr x10, [x10, x12, lsl #3]");                         // does this class reserve a dynamic-property tail?
    emitter.instruction("cbz x10, __rt_nbn_no_dyn_hash");                       // classes without the tail keep their layout untouched
    emitter.instruction("str x0, [sp, #40]");                                   // save the object across the hash allocation (obj_size slot is free now)
    emitter.instruction("mov x0, #4");                                          // initial capacity of the dynamic-property hash
    emitter.instruction("mov x1, #7");                                          // value_type = 7 (boxed Mixed)
    emitter.instruction("bl __rt_hash_new");                                    // x0 = empty dynamic-property hash
    emitter.instruction("mov x9, x0");                                          // keep the hash while the object and layout are reloaded
    emitter.instruction("ldr x0, [sp, #40]");                                   // restore the object pointer
    emitter.instruction("ldr x12, [sp, #32]");                                  // reload the matched class_id
    abi::emit_symbol_address(emitter, "x10", "_class_object_payload_sizes");
    emitter.instruction("ldr x10, [x10, x12, lsl #3]");                         // class-declared payload size
    emitter.instruction("sub x10, x10, #8");                                    // the dynamic-property pointer is the final payload word
    emitter.instruction("str x9, [x0, x10]");                                   // publish the hash in the object's tail slot
    emitter.label("__rt_nbn_no_dyn_hash");
    // -- run the per-class property-default thunk, if this class has one --
    emitter.instruction("ldr x12, [sp, #32]");                                  // reload the matched class_id
    abi::emit_symbol_address(emitter, "x10", "_class_propinit_ptrs");
    emitter.instruction("ldr x10, [x10, x12, lsl #3]");                         // _class_propinit_ptrs[class_id] (0 = no defaults)
    emitter.instruction("cbz x10, __rt_nbn_no_propinit");                       // class has no property defaults: skip
    emitter.instruction("str x0, [sp, #40]");                                   // save the object across the thunk (obj_size slot is free now)
    emitter.instruction("blr x10");                                             // _class_propinit_<id>(this = object in x0)
    emitter.instruction("ldr x0, [sp, #40]");                                   // restore the object pointer (the thunk may clobber x0)
    emitter.label("__rt_nbn_no_propinit");
    emitter.label("__rt_nbn_return_allocated");
    if native_validation {
        abi::emit_call_label(emitter, "__rt_reference_sources_bind_object");
    }
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the frame
    emitter.instruction("ret");                                                 // return the object pointer

    emitter.label("__rt_nbn_miss");
    emitter.instruction("mov x0, #0");                                          // no class with that name
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the frame
    emitter.instruction("ret");                                                 // return null
}

/// Emits the Linux x86_64 object runtime helper for new by name.
fn emit_new_by_name_linux_x86_64(emitter: &mut Emitter, native_validation: bool) {
    emitter.blank();
    emitter.comment("--- runtime: new_by_name ---");
    emitter.label_global("__rt_new_by_name");

    // Frame (rbp-relative): [-8) name_ptr [-16) name_len [-24) entry cursor
    //   [-32) class_id stash [-40) obj_size stash [-48) entry index stash.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 48");                                         // helper frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the name pointer (elephc string ABI: rax)
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the name length (elephc string ABI: rdx)

    // -- load the lookup-table cursor + bound --
    abi::emit_load_symbol_to_reg(emitter, "r9", "_classes_by_name_count", 0); // r9 = entry count
    emitter.instruction("test r9, r9");                                         // empty registry?
    emitter.instruction("jz __rt_nbn_miss_x86");                                // no entries → no match
    abi::emit_symbol_address(emitter, "r10", "_classes_by_name"); // r10 = table base
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // entry cursor
    emitter.instruction("xor r11, r11");                                        // entry index

    emitter.label("__rt_nbn_loop_x86");
    emitter.instruction("cmp r11, r9");                                         // scanned every registered class?
    emitter.instruction("jge __rt_nbn_miss_x86");                               // exhausted the table without a match
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the entry cursor
    emitter.instruction("mov rcx, QWORD PTR [r10 + 8]");                        // stored name length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload the input name length
    emitter.instruction("cmp rcx, rdx");                                        // length mismatch?
    emitter.instruction("jne __rt_nbn_skip_x86");                               // skip on length mismatch
    emitter.instruction("mov QWORD PTR [rbp - 48], r11");                       // save the entry index across the string helper
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the input name pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the input name length
    emitter.instruction("mov rdx, QWORD PTR [r10]");                            // stored class-name pointer
    emitter.instruction("call __rt_strcasecmp");                                // compare class names case-insensitively
    emitter.instruction("mov r11, QWORD PTR [rbp - 48]");                       // restore the entry index after the string helper
    emitter.instruction("test rax, rax");                                       // did the class names match case-insensitively?
    emitter.instruction("je __rt_nbn_match_x86");                               // full match: allocate the object
    emitter.instruction("jmp __rt_nbn_skip_x86");                               // mismatch: try the next entry

    emitter.label("__rt_nbn_skip_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the entry cursor
    emitter.instruction("add r10, 32");                                         // advance to the next 32-byte entry
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // persist the cursor
    emitter.instruction("add r11, 1");                                          // advance the entry index
    abi::emit_load_symbol_to_reg(emitter, "r9", "_classes_by_name_count", 0); // reload the count (lost across the table walk)
    emitter.instruction("jmp __rt_nbn_loop_x86");                               // continue scanning

    emitter.label("__rt_nbn_match_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the matched entry cursor
    emitter.instruction("mov rcx, QWORD PTR [r10 + 16]");                       // class_id
    emitter.instruction("mov rdx, QWORD PTR [r10 + 24]");                       // obj_size
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // stash class_id
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // stash obj_size
    abi::emit_symbol_address(emitter, "r10", "_class_initcheck_ptrs");
    emitter.instruction("mov r10, QWORD PTR [r10 + rcx*8]");                    // preallocation default-error thunk
    emitter.instruction("test r10, r10");                                       // valid defaults need no early check
    emitter.instruction("jz __rt_nbn_initcheck_ok_x86");                        // skip the absent error thunk
    emitter.instruction("xor edi, edi");                                        // invalid thunk never uses a this operand
    emitter.instruction("call r10");                                            // raise the EIR default error before allocating
    emitter.label("__rt_nbn_initcheck_ok_x86");
    emit_runtime_managed_match_x86_64(emitter);

    // -- allocate the object payload --
    emitter.label("__rt_nbn_generic_alloc_x86");
    emitter.instruction("mov rax, rdx");                                        // allocation size
    emitter.instruction("call __rt_heap_alloc");                                // rax = object pointer
    emitter.instruction(&format!(
        "mov r10, 0x{:x}",
        crate::codegen_support::sentinels::x86_64_heap_kind_word(4)
    ));                                                                         // object heap-kind word with the x86_64 marker
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the uniform heap header
    emitter.instruction("call __rt_object_handle_acquire");                     // bind the new object to its PHP object handle
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload class_id
    emitter.instruction("mov QWORD PTR [rax], rcx");                            // class_id at offset 0

    // -- zero the property region [obj+8 .. obj+obj_size) --
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // obj_size
    emitter.instruction("mov rcx, 8");                                          // start past the class_id header
    emitter.label("__rt_nbn_zero_x86");
    emitter.instruction("cmp rcx, rdx");                                        // every byte zeroed?
    emitter.instruction("jge __rt_nbn_done_x86");                               // property region cleared
    emitter.instruction("mov QWORD PTR [rax + rcx], 0");                        // 8-byte zero store
    emitter.instruction("add rcx, 8");                                          // advance the zero cursor
    emitter.instruction("jmp __rt_nbn_zero_x86");                               // continue zeroing

    emitter.label("__rt_nbn_done_x86");
    // -- a class with a dynamic-property tail gets its empty hash now, exactly as `new C` does --
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the matched class_id
    abi::emit_symbol_address(emitter, "r10", "_class_object_dynamic_prop_flags");
    emitter.instruction("mov r10, QWORD PTR [r10 + rcx*8]");                    // does this class reserve a dynamic-property tail?
    emitter.instruction("test r10, r10");                                       // classes without the tail keep their layout untouched
    emitter.instruction("jz __rt_nbn_no_dyn_hash_x86");                         // skip the hash allocation
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the object across the hash allocation (obj_size slot is free now)
    emitter.instruction("mov edi, 4");                                          // initial capacity of the dynamic-property hash
    emitter.instruction("mov esi, 7");                                          // value_type = 7 (boxed Mixed)
    emitter.instruction("call __rt_hash_new");                                  // rax = empty dynamic-property hash
    emitter.instruction("mov rdx, rax");                                        // keep the hash while the object and layout are reloaded
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // restore the object pointer
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the matched class_id
    abi::emit_symbol_address(emitter, "r10", "_class_object_payload_sizes");
    emitter.instruction("mov r10, QWORD PTR [r10 + rcx*8]");                    // class-declared payload size
    emitter.instruction("mov QWORD PTR [rax + r10 - 8], rdx");                  // publish the hash in the final payload word (the tail slot)
    emitter.label("__rt_nbn_no_dyn_hash_x86");
    // -- run the per-class property-default thunk, if this class has one --
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the matched class_id
    abi::emit_symbol_address(emitter, "r10", "_class_propinit_ptrs"); // property-init thunk table base
    emitter.instruction("mov r10, QWORD PTR [r10 + rcx*8]");                    // _class_propinit_ptrs[class_id] (0 = no defaults)
    emitter.instruction("test r10, r10");                                       // does this class have a property-init thunk?
    emitter.instruction("jz __rt_nbn_no_propinit_x86");                         // class has no property defaults: skip
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the object across the thunk (obj_size slot is free now)
    emitter.instruction("mov rdi, rax");                                        // this = object (first SysV argument)
    emitter.instruction("call r10");                                            // _class_propinit_<id>(this)
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // restore the object pointer (the thunk may clobber rax)
    emitter.label("__rt_nbn_no_propinit_x86");
    emitter.label("__rt_nbn_return_allocated_x86");
    if native_validation {
        abi::emit_reg_move(emitter, "rdi", "rax");
        abi::emit_call_label(emitter, "__rt_reference_sources_bind_object");
    }
    emitter.instruction("add rsp, 48");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the object pointer

    emitter.label("__rt_nbn_miss_x86");
    emitter.instruction("xor eax, eax");                                        // no class with that name
    emitter.instruction("add rsp, 48");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return null
}

/// Emits ARM64 class-id checks for runtime-managed builtin payload layouts.
fn emit_runtime_managed_match_aarch64(emitter: &mut Emitter) {
    emitter.instruction("ldr x12, [sp, #32]");                                  // reload matched class id for runtime-managed allocation checks
    emitter.instruction("mov x1, xzr");                                         // SplDoublyLinkedList default mode: FIFO, no fix bit
    abi::emit_symbol_address(emitter, "x10", "_spl_dll_class_id");
    emitter.instruction("ldr x10, [x10]");                                      // load SplDoublyLinkedList class id
    emitter.instruction("cmp x12, x10");                                        // is the requested class SplDoublyLinkedList?
    emitter.instruction("b.eq __rt_nbn_alloc_spl_dll");                         // allocate the SPL list payload for SplDoublyLinkedList
    emitter.instruction("mov x1, #6");                                          // SplStack default mode: FIX | LIFO
    abi::emit_symbol_address(emitter, "x10", "_spl_stack_class_id");
    emitter.instruction("ldr x10, [x10]");                                      // load SplStack class id
    emitter.instruction("cmp x12, x10");                                        // is the requested class SplStack?
    emitter.instruction("b.eq __rt_nbn_alloc_spl_dll");                         // allocate the shared SPL list payload for SplStack
    emitter.instruction("mov x1, #4");                                          // SplQueue default mode: FIX
    abi::emit_symbol_address(emitter, "x10", "_spl_queue_class_id");
    emitter.instruction("ldr x10, [x10]");                                      // load SplQueue class id
    emitter.instruction("cmp x12, x10");                                        // is the requested class SplQueue?
    emitter.instruction("b.eq __rt_nbn_alloc_spl_dll");                         // allocate the shared SPL list payload for SplQueue
    abi::emit_symbol_address(emitter, "x10", "_spl_fixed_array_class_id");
    emitter.instruction("ldr x10, [x10]");                                      // load SplFixedArray class id
    emitter.instruction("cmp x12, x10");                                        // is the requested class SplFixedArray?
    emitter.instruction("b.eq __rt_nbn_alloc_spl_fixed");                       // allocate the SPL fixed-array payload with size zero
    emitter.instruction("b __rt_nbn_generic_alloc");                            // continue with the generic property-object allocator
    emitter.label("__rt_nbn_alloc_spl_dll");
    emitter.instruction("mov x0, x12");                                         // pass the matched concrete SPL list class id
    emitter.instruction("bl __rt_spl_dll_new");                                 // allocate the runtime-managed SPL list object layout
    emitter.instruction("b __rt_nbn_return_allocated");                         // return the initialized runtime-managed object
    emitter.label("__rt_nbn_alloc_spl_fixed");
    emitter.instruction("mov x0, x12");                                         // pass the matched SplFixedArray class id
    emitter.instruction("mov x1, xzr");                                         // default dynamic size is zero before constructor dispatch
    emitter.instruction("bl __rt_spl_fixed_new");                               // allocate the runtime-managed fixed-array object layout
    emitter.instruction("b __rt_nbn_return_allocated");                         // return the initialized runtime-managed object
}

/// Emits x86_64 class-id checks for runtime-managed builtin payload layouts.
fn emit_runtime_managed_match_x86_64(emitter: &mut Emitter) {
    emitter.instruction("xor esi, esi");                                        // SplDoublyLinkedList default mode: FIFO, no fix bit
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_dll_class_id", 0);
    emitter.instruction("cmp rcx, r10");                                        // is the requested class SplDoublyLinkedList?
    emitter.instruction("je __rt_nbn_alloc_spl_dll_x86");                       // allocate the SPL list payload for SplDoublyLinkedList
    emitter.instruction("mov esi, 6");                                          // SplStack default mode: FIX | LIFO
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_stack_class_id", 0);
    emitter.instruction("cmp rcx, r10");                                        // is the requested class SplStack?
    emitter.instruction("je __rt_nbn_alloc_spl_dll_x86");                       // allocate the shared SPL list payload for SplStack
    emitter.instruction("mov esi, 4");                                          // SplQueue default mode: FIX
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_queue_class_id", 0);
    emitter.instruction("cmp rcx, r10");                                        // is the requested class SplQueue?
    emitter.instruction("je __rt_nbn_alloc_spl_dll_x86");                       // allocate the shared SPL list payload for SplQueue
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_fixed_array_class_id", 0);
    emitter.instruction("cmp rcx, r10");                                        // is the requested class SplFixedArray?
    emitter.instruction("je __rt_nbn_alloc_spl_fixed_x86");                     // allocate the SPL fixed-array payload with size zero
    emitter.instruction("jmp __rt_nbn_generic_alloc_x86");                      // continue with the generic property-object allocator
    emitter.label("__rt_nbn_alloc_spl_dll_x86");
    emitter.instruction("mov rdi, rcx");                                        // pass the matched concrete SPL list class id
    emitter.instruction("call __rt_spl_dll_new");                               // allocate the runtime-managed SPL list object layout
    emitter.instruction("jmp __rt_nbn_return_allocated_x86");                   // return the initialized runtime-managed object
    emitter.label("__rt_nbn_alloc_spl_fixed_x86");
    emitter.instruction("mov rdi, rcx");                                        // pass the matched SplFixedArray class id
    emitter.instruction("xor esi, esi");                                        // default dynamic size is zero before constructor dispatch
    emitter.instruction("call __rt_spl_fixed_new");                             // allocate the runtime-managed fixed-array object layout
    emitter.instruction("jmp __rt_nbn_return_allocated_x86");                   // return the initialized runtime-managed object
}
