//! Purpose:
//! Emits the x86_64 boxed-object shallow-clone wrapper.
//!
//! Called from:
//! - The eval bridge runtime facade and sibling bridge emitters.
//!
//! Key details:
//! - Runtime-managed payload rejection and Mixed boxing preserve ownership.
//! - The Mixed cell is built by hand so the allocator's single clone reference is
//!   TRANSFERRED into it. Boxing through `__rt_mixed_from_value` would retain a second
//!   owner that nothing releases, and compensating for that with a refcount decrement
//!   would mutate an object refcount by hand. Neither is needed: the cell simply adopts
//!   the reference the allocation already produced.

use elephc_memoir::{ValueTag, values::owned_payload};

use super::*;

/// Emits the x86_64 native wrapper for cloning boxed object cells.
pub(super) fn emit_x86_64_object_clone_shallow_wrapper(emitter: &mut Emitter, native_validation: bool) {
    emitter.label_global("__rt_object_clone_shallow_boxed");
    emitter.instruction("push rbp");                                            // preserve the Rust caller frame pointer across clone calls
    emitter.instruction("mov rbp, rsp");                                        // establish a stable clone wrapper frame pointer
    emitter.instruction("sub rsp, 64");                                         // reserve source, clone, descriptor, counters, and payload slots
    emitter.instruction("test rdi, rdi");                                       // null handles cannot be cloned as objects
    emitter.instruction("jz __rt_object_clone_shallow_boxed_null_x86");         // branch to the null sentinel for null handles
    elephc_memoir::layout::emit_load_mixed_tag(emitter, "r10", "rdi");
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::OBJECT);                                          // tag 6 = object
    emitter.instruction("jne __rt_object_clone_shallow_boxed_null_x86");        // non-object values cannot be cloned by this bridge
    elephc_memoir::layout::emit_load_mixed_low(emitter, "r10", "rdi");
    emit_branch_if_null_container(
        emitter,
        "r10",
        "r11",
        "__rt_object_clone_shallow_boxed_null_x86",
    );
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // save the source object payload pointer
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "rax", "r10");
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save class id across allocation and ownership calls
    emit_x86_64_reject_runtime_managed_clone_classes(emitter, "rax", "__rt_object_clone_shallow_boxed_null_x86");
    abi::emit_load_symbol_to_reg(emitter, "r11", "_class_gc_desc_count", 0);
    emitter.instruction("cmp rax, r11");                                        // is this class id inside the descriptor table?
    emitter.instruction("jae __rt_object_clone_shallow_boxed_null_x86");        // unknown class layouts cannot be cloned by the eval bridge
    abi::emit_symbol_address(emitter, "r11", "_class_gc_desc_ptrs");
    emitter.instruction("mov r11, QWORD PTR [r11 + rax * 8]");                  // load the class property-tag descriptor pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], r11");                       // save descriptor pointer for the property-copy loop
    abi::emit_symbol_address(emitter, "r11", "_class_object_payload_sizes");
    emitter.instruction("mov rcx, QWORD PTR [r11 + rax * 8]");                  // load the class-declared object payload size
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // save payload size for allocation and dyn-prop detection
    abi::emit_symbol_address(emitter, "r11", "_class_object_allocation_sizes");
    emitter.instruction("mov rax, QWORD PTR [r11 + rax * 8]");                  // include ordinary Throwable construction metadata in the allocation
    elephc_memoir::values::object_storage::emit_allocate_object(emitter);
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // reload the source class id
    elephc_memoir::values::object_storage::emit_store_class_id(emitter, "rcx", "rax");
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the clone object payload pointer
    abi::emit_symbol_address(emitter, "r11", "_class_throwable_line_offsets");
    emitter.instruction("mov r11, QWORD PTR [r11 + rcx * 8]");                  // locate optional ordinary Throwable construction metadata
    emitter.instruction("test r11, r11");                                       // ordinary classes do not carry Throwable metadata
    emitter.instruction("jz __rt_clone_line_copied_x86");                       // skip the metadata copy for non-Throwable classes
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the source object independently of its physical layout
    super::super::exceptions::emit_creation_line_load(emitter, "r8", "rax", "r10", "__rt_clone_source");
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // recover the clone pointer after reading the source line
    emitter.instruction("mov QWORD PTR [r8 + r11], rax");                       // copy metadata outside the clone's PHP property region
    emitter.label("__rt_clone_line_copied_x86");
    elephc_memoir::values::object_clone_slots::emit_boxed_slot_count(emitter);

    elephc_memoir::values::object_clone_slots::emit_tagged_slots(emitter);

    elephc_memoir::values::object_clone_slots::emit_boxed_dynamic_hash(emitter);

    emitter.label("__rt_object_clone_shallow_boxed_box_x86");
    if native_validation {
        emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                   // register the completed clone before exposing its owning box
        abi::emit_call_label(emitter, "__rt_reference_sources_bind_object");
    }
    owned_payload::emit_owned_pointer_from_slot(emitter, ValueTag::OBJECT, "QWORD PTR [rbp - 16]");
    emitter.instruction("jmp __rt_object_clone_shallow_boxed_done_x86");        // skip the null sentinel after a successful clone

    emitter.label("__rt_object_clone_shallow_boxed_null_x86");
    emitter.instruction("xor eax, eax");                                        // return a null C pointer for unsupported clone inputs
    emitter.label("__rt_object_clone_shallow_boxed_done_x86");
    emitter.instruction("add rsp, 64");                                         // release clone wrapper spill slots
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the boxed clone or null failure sentinel
}
