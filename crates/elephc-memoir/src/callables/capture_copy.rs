//! Purpose:
//! Checks and copies the by-value capture storage of a shallow-copyable callable descriptor.
//!
//! Called from:
//! - The compiler runtime adapter that materializes a distinct Closure.
//!
//! Key details:
//! - References, owned strings and untyped captures require a different copy protocol.
//! - Copying heap capture words creates an independent owner for every copied value.

use crate::{Arch, Emitter};

use super::layout::{self as callable_layout, BindingField, BindingTag, DescriptorField, EnvironmentField};

/// Records the capture count and branches to allocation or fallback according to capture storage.
pub fn emit_copy_shape(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            // -- every capture must be a by-value scalar or heap value --
            emitter.label("__rt_callable_closure_copy_shape");
            emitter.instruction("str xzr, [sp, #8]");                           // default to a descriptor without captures
            emitter.instruction("ldr x9, [sp, #0]");                            // reload the source descriptor
            callable_layout::emit_load_descriptor_field(
                emitter,
                "x10",
                "x9",
                DescriptorField::Environment,
            );
            emitter.instruction("cbz x10, __rt_callable_closure_copy_alloc");   // no environment, no captures
            callable_layout::emit_load_environment_field(
                emitter,
                "x11",
                "x10",
                EnvironmentField::CaptureCount,
            );
            emitter.instruction("str x11, [sp, #8]");                           // remember how many slots to copy
            emitter.instruction("cbz x11, __rt_callable_closure_copy_alloc");   // no captures to copy
            callable_layout::emit_load_environment_field(
                emitter,
                "x12",
                "x10",
                EnvironmentField::Captures,
            );
            emitter.instruction("cbz x12, __rt_callable_closure_copy_retain");  // untyped captures cannot be retained safely
            emitter.instruction("mov x13, #0");                                 // start with the first capture
            emitter.label("__rt_callable_closure_copy_check");
            emitter.instruction("cmp x13, x11");                                // has every capture been checked?
            emitter.instruction("b.hs __rt_callable_closure_copy_alloc");       // the shape can be copied
            callable_layout::emit_binding_row_address(emitter, "x14", "x12", "x13", "x15");
            callable_layout::emit_load_binding_field(emitter, "x15", "x14", BindingField::ByRef);
            emitter.instruction("cbnz x15, __rt_callable_closure_copy_retain"); // a reference capture owns a cell lease
            callable_layout::emit_load_binding_field(emitter, "x15", "x14", BindingField::Tag);
            callable_layout::emit_compare_binding_tag(emitter, "x15", BindingTag::STRING);
            emitter.instruction("b.eq __rt_callable_closure_copy_retain");      // a string capture would need its own copy
            emitter.instruction("add x13, x13, #1");                            // check the next capture
            emitter.instruction("b __rt_callable_closure_copy_check");          // continue the shape check
        }
        Arch::X86_64 => {
            // -- every capture must be a by-value scalar or heap value --
            emitter.label("__rt_callable_closure_copy_shape");
            emitter.instruction("mov QWORD PTR [rsp+8], 0");                    // default to a descriptor without captures
            emitter.instruction("mov r9, [rsp]");                               // reload the source descriptor
            callable_layout::emit_load_descriptor_field(
                emitter,
                "r10",
                "r9",
                DescriptorField::Environment,
            );
            emitter.instruction("test r10, r10");                               // is there an environment?
            emitter.instruction("jz __rt_callable_closure_copy_alloc");         // no environment, no captures
            callable_layout::emit_load_environment_field(
                emitter,
                "r11",
                "r10",
                EnvironmentField::CaptureCount,
            );
            emitter.instruction("mov [rsp+8], r11");                            // remember how many slots to copy
            emitter.instruction("test r11, r11");                               // are there captures?
            emitter.instruction("jz __rt_callable_closure_copy_alloc");         // no captures to copy
            callable_layout::emit_load_environment_field(
                emitter,
                "r10",
                "r10",
                EnvironmentField::Captures,
            );
            emitter.instruction("test r10, r10");                               // are the captures typed?
            emitter.instruction("jz __rt_callable_closure_copy_retain");        // untyped captures cannot be retained safely
            emitter.instruction("xor ecx, ecx");                                // start with the first capture
            emitter.label("__rt_callable_closure_copy_check");
            emitter.instruction("cmp rcx, r11");                                // has every capture been checked?
            emitter.instruction("jae __rt_callable_closure_copy_alloc");        // the shape can be copied
            callable_layout::emit_binding_row_address(emitter, "rdx", "r10", "rcx", "rax");
            callable_layout::emit_load_binding_field(emitter, "rax", "rdx", BindingField::ByRef);
            emitter.instruction("cmp rax, 0");                                  // is it a reference capture?
            emitter.instruction("jne __rt_callable_closure_copy_retain");       // a reference capture owns a cell lease
            callable_layout::emit_load_binding_field(emitter, "rax", "rdx", BindingField::Tag);
            callable_layout::emit_compare_binding_tag(emitter, "rax", BindingTag::STRING);
            emitter.instruction("je __rt_callable_closure_copy_retain");        // a string capture would need its own copy
            emitter.instruction("inc rcx");                                     // check the next capture
            emitter.instruction("jmp __rt_callable_closure_copy_check");        // continue the shape check
        }
    }
}

/// Copies all capture words, retains managed values and returns the new descriptor in the result register.
pub fn emit_copy_and_retain(emitter: &mut impl Emitter) {
    let capture = callable_layout::RUNTIME_CAPTURE_OFFSET;
    match emitter.arch() {
        Arch::AArch64 => {
            // -- copy every capture slot --
            emitter.instruction("ldr x10, [sp, #8]");                           // reload the capture count
            emitter.instruction(&format!("mov x14, #{capture}"));               // offset of the first capture slot
            callable_layout::emit_runtime_descriptor_size(emitter, "x15", "x10");
            emitter.label("__rt_callable_closure_copy_slot");
            emitter.instruction("cmp x14, x15");                                // has every slot been copied?
            emitter.instruction("b.hs __rt_callable_closure_copy_slots_done");  // continue with the capture owners
            emitter.instruction("ldr x2, [x1, x14]");                           // load a capture word
            emitter.instruction("str x2, [x0, x14]");                           // store it into the Closure
            emitter.instruction("add x14, x14, #8");                            // advance to the next capture word
            emitter.instruction("b __rt_callable_closure_copy_slot");           // continue copying
            emitter.label("__rt_callable_closure_copy_slots_done");

            // -- the Closure owns its own reference to every heap capture --
            emitter.instruction("str xzr, [sp, #24]");                          // start with the first capture
            emitter.label("__rt_callable_closure_copy_owner");
            emitter.instruction("ldr x13, [sp, #24]");                          // reload the capture index
            emitter.instruction("ldr x10, [sp, #8]");                           // reload the capture count
            emitter.instruction("cmp x13, x10");                                // has every capture been retained?
            emitter.instruction("b.hs __rt_callable_closure_copy_done");        // return the Closure
            emitter.instruction("ldr x9, [sp, #0]");                            // reload the source descriptor
            callable_layout::emit_load_descriptor_field(
                emitter,
                "x10",
                "x9",
                DescriptorField::Environment,
            );
            callable_layout::emit_load_environment_field(
                emitter,
                "x12",
                "x10",
                EnvironmentField::Captures,
            );
            callable_layout::emit_binding_row_address(emitter, "x14", "x12", "x13", "x15");
            callable_layout::emit_load_binding_field(emitter, "x15", "x14", BindingField::Tag);
            for tag in BindingTag::HEAP_OWNING {
                callable_layout::emit_compare_binding_tag(emitter, "x15", tag);
                emitter.instruction("b.eq __rt_callable_closure_copy_owned");   // retain it
            }
            emitter.instruction("b __rt_callable_closure_copy_next");           // scalars and borrowed words own nothing
            emitter.label("__rt_callable_closure_copy_owned");
            emitter.instruction("ldr x0, [sp, #16]");                           // reload the new Closure
            callable_layout::emit_runtime_capture_address(emitter, "x0", "x0", "x13", "x14");
            emitter.instruction("ldr x0, [x0]");                                // pass the captured heap value to the incref helper
            emitter.instruction("bl __rt_incref");                              // the Closure owns its own reference to the capture
            emitter.label("__rt_callable_closure_copy_next");
            emitter.instruction("ldr x13, [sp, #24]");                          // reload the capture index
            emitter.instruction("add x13, x13, #1");                            // advance to the next capture
            emitter.instruction("str x13, [sp, #24]");                          // persist the capture index
            emitter.instruction("b __rt_callable_closure_copy_owner");          // continue retaining captures
            emitter.label("__rt_callable_closure_copy_done");
            emitter.instruction("ldr x0, [sp, #16]");                           // return the new Closure
        }
        Arch::X86_64 => {
            // -- copy every capture slot --
            emitter.instruction("mov rcx, [rsp+8]");                            // reload the capture count
            callable_layout::emit_runtime_descriptor_size(emitter, "rcx", "rcx");
            emitter.instruction(&format!("mov rdx, {capture}"));                // offset of the first capture slot
            emitter.label("__rt_callable_closure_copy_slot");
            emitter.instruction("cmp rdx, rcx");                                // has every slot been copied?
            emitter.instruction("jae __rt_callable_closure_copy_slots_done");   // continue with the capture owners
            emitter.instruction("mov r10, [r9+rdx]");                           // load a capture word
            emitter.instruction("mov [rax+rdx], r10");                          // store it into the Closure
            emitter.instruction("add rdx, 8");                                  // advance to the next capture word
            emitter.instruction("jmp __rt_callable_closure_copy_slot");         // continue copying
            emitter.label("__rt_callable_closure_copy_slots_done");

            // -- the Closure owns its own reference to every heap capture --
            emitter.instruction("mov QWORD PTR [rsp+24], 0");                   // start with the first capture
            emitter.label("__rt_callable_closure_copy_owner");
            emitter.instruction("mov rcx, [rsp+24]");                           // reload the capture index
            emitter.instruction("cmp rcx, [rsp+8]");                            // has every capture been retained?
            emitter.instruction("jae __rt_callable_closure_copy_done");         // return the Closure
            emitter.instruction("mov r9, [rsp]");                               // reload the source descriptor
            callable_layout::emit_load_descriptor_field(
                emitter,
                "r10",
                "r9",
                DescriptorField::Environment,
            );
            callable_layout::emit_load_environment_field(
                emitter,
                "r10",
                "r10",
                EnvironmentField::Captures,
            );
            callable_layout::emit_binding_row_address(emitter, "rdx", "r10", "rcx", "rax");
            callable_layout::emit_load_binding_field(emitter, "rdx", "rdx", BindingField::Tag);
            for tag in BindingTag::HEAP_OWNING {
                callable_layout::emit_compare_binding_tag(emitter, "rdx", tag);
                emitter.instruction("je __rt_callable_closure_copy_owned");     // retain it
            }
            emitter.instruction("jmp __rt_callable_closure_copy_next");         // scalars and borrowed words own nothing
            emitter.label("__rt_callable_closure_copy_owned");
            emitter.instruction("mov rax, [rsp+16]");                           // reload the new Closure
            callable_layout::emit_runtime_capture_address(emitter, "rax", "rax", "rcx", "r10");
            emitter.instruction("mov rax, [rax]");                              // pass the captured heap value to the incref helper
            emitter.instruction("call __rt_incref");                            // the Closure owns its own reference to the capture
            emitter.label("__rt_callable_closure_copy_next");
            emitter.instruction("inc QWORD PTR [rsp+24]");                      // advance to the next capture
            emitter.instruction("jmp __rt_callable_closure_copy_owner");        // continue retaining captures
            emitter.label("__rt_callable_closure_copy_done");
            emitter.instruction("mov rax, [rsp+16]");                           // return the new Closure
        }
    }
}
