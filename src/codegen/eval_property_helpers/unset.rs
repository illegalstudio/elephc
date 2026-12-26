//! Purpose:
//! Removes native fixed instance properties from eval.
//!
//! Called from:
//! - The eval property helper emitter and Magician's authorized property-unset path.
//!
//! Key details:
//! - Uses the getter frame layout so visibility and private-shadow dispatch stay shared.
//! - Clears storage before releasing its previous owner, including reentrant destructors.
//! - A name that is no declared slot is removed from the receiver's dynamic-property hash.
//! - Returns false when there is nothing to remove, so eval can update its own storage.

use super::*;

/// Emits the native fixed-property unset entry point for every supported target.
pub(super) fn emit_property_unset_helper(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    slots: &[EvalPropertySlot],
) {
    super::unset_boundary::emit(module, emitter);
    let slots = slots
        .iter()
        .filter(|slot| slot.is_reference || slot.is_declared || slot_supports_untyped_unset_marker(slot))
        .cloned()
        .collect::<Vec<_>>();
    let fail = "__elephc_eval_value_typed_property_unset_miss";
    let dynamic = "__elephc_eval_value_typed_property_unset_dynamic";
    let done = "__elephc_eval_value_typed_property_unset_done";
    let reference_error = "__rt_eval_reference_property_unset_error";
    if slots.iter().any(|slot| slot.is_reference) {
        let (message, length) = data.add_string(b"Unsupported unset(): by-reference property");
        crate::codegen_support::runtime::reference_cells::emit_reference_escape_error(
            emitter, reference_error, &message, length as i64,
        );
    }
    emitter.blank();
    emitter.label_global("__rt_eval_typed_property_unset");
    match module.target.arch {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #80");                             // reserve the shared getter-layout frame
            emitter.instruction("stp x29, x30, [sp, #64]");                     // preserve the caller frame across visibility and release helpers
            emitter.instruction("add x29, sp, #64");                            // establish the helper frame pointer
            emitter.instruction("str x1, [sp]");                                // preserve the requested property name
            emitter.instruction("str x2, [sp, #8]");                            // preserve its byte length
            emitter.instruction("str x3, [sp, #32]");                           // preserve the authorized class scope
            emitter.instruction("str x4, [sp, #40]");                           // preserve the scope length
            emitter.instruction(&format!("cbz x0, {fail}"));                    // missing receivers have no native slot
            abi::emit_call_label(emitter, "__rt_mixed_unbox");
            emitter.instruction("cmp x0, #6");                                  // require an object payload before accessing its layout
            emitter.instruction(&format!("b.ne {fail}"));                       // reject non-object receivers
            emitter.instruction("str x1, [sp, #16]");                           // root the raw receiver in the shared property-dispatch spill
            emitter.instruction("ldr x9, [x1]");                                // select slots using the physical native class id
            emit_aarch64_property_dispatch(module, emitter, data, &slots, "unset", dynamic);
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the Rust caller frame
            emitter.instruction("mov rbp, rsp");                                // establish the helper frame pointer
            emitter.instruction("sub rsp, 48");                                 // reserve the aligned shared getter-layout frame
            emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                // preserve the requested property name
            emitter.instruction("mov QWORD PTR [rbp - 16], rdx");               // preserve its byte length
            emitter.instruction("mov QWORD PTR [rbp - 40], rcx");               // preserve the authorized class scope
            emitter.instruction("mov QWORD PTR [rbp - 48], r8");                // preserve the scope length
            emitter.instruction("test rdi, rdi");                               // reject a missing receiver before unboxing
            emitter.instruction(&format!("jz {fail}"));                         // missing receivers have no native slot
            emitter.instruction("mov rax, rdi");                                // pass the boxed receiver through the internal runtime ABI
            abi::emit_call_label(emitter, "__rt_mixed_unbox");
            emitter.instruction("cmp rax, 6");                                  // require an object payload before accessing its layout
            emitter.instruction(&format!("jne {fail}"));                        // reject non-object receivers
            emitter.instruction("mov QWORD PTR [rbp - 24], rdi");               // preserve the receiver in the shared property-dispatch spill
            emitter.instruction("mov r11, QWORD PTR [rdi]");                    // select slots using the physical native class id
            emit_x86_64_property_dispatch(module, emitter, data, &slots, "unset", dynamic);
        }
    }
    emitter.label(dynamic);
    emit_dynamic_unset(emitter, fail, done);
    for slot in &slots {
        emitter.label(&slot_body_label(module, slot, "unset"));
        if slot.is_reference {
            let owned = (slot.is_declared || slot_supports_untyped_unset_marker(slot))
                && module.class_infos.get(&slot.class_name)
                .is_some_and(|class| class.property_slot_owns_reference((slot.offset - 8) / 16));
            if owned {
                let base = match emitter.target.arch {
                    Arch::AArch64 => {
                        emitter.instruction("ldr x9, [sp, #16]");               // recover the receiver before addressing its physical reference slot
                        "x9"
                    }
                    Arch::X86_64 => {
                        emitter.instruction("mov r11, QWORD PTR [rbp - 24]");   // recover the receiver before addressing its physical reference slot
                        "r11"
                    }
                };
                crate::codegen_support::runtime::reference_cells::emit_owned_property_unset(
                    emitter, base, slot.offset,
                );
                abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 1);
                abi::emit_jump(emitter, done);
            } else {
                abi::emit_jump(emitter, reference_error);
            }
            continue;
        }
        emit_unset_slot(emitter, slot);
        abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 1);
        abi::emit_jump(emitter, done);
    }
    emitter.label(fail);
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
    emitter.label(done);
    match module.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldp x29, x30, [sp, #64]");                     // restore the caller frame and return address
            emitter.instruction("add sp, sp, #80");                             // release the helper frame
        }
        Arch::X86_64 => {
            emitter.instruction("leave");                                       // restore the caller stack and frame pointer
        }
    }
    abi::emit_return(emitter);
}

/// Removes the requested key from the receiver's dynamic-property hash, if it holds it.
fn emit_dynamic_unset(emitter: &mut Emitter, fail: &str, done: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x0, [sp, #16]");                           // recover the receiver after declared-property dispatch missed
            abi::emit_call_label(emitter, super::dynamic_properties::SLOT_HELPER);
            emitter.instruction(&format!("cbz x0, {fail}"));                    // the layout permits no property hash
            emitter.instruction("str x0, [sp, #32]");                           // keep the hash-slot address across the runtime calls
            emitter.instruction("ldr x0, [x0]");                                // load the current property hash
            emitter.instruction(&format!("cbz x0, {fail}"));                    // an unallocated hash holds nothing
            emitter.instruction("ldr x1, [sp]");                                // recover the property-name pointer
            emitter.instruction("ldr x2, [sp, #8]");                            // recover its byte length
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction(&format!("cbz x4, {fail}"));                    // an absent key leaves eval to handle the name
            emitter.instruction("ldr x9, [sp, #32]");                           // recover the hash-slot address
            emitter.instruction("ldr x0, [x9]");                                // pass the table to the copy-on-write split
            abi::emit_call_label(emitter, "__rt_hash_ensure_unique");
            emitter.instruction("ldr x9, [sp, #32]");                           // recover the hash-slot address
            emitter.instruction("str x0, [x9]");                                // publish the unique table before releasing the entry
            emitter.instruction("ldr x1, [sp]");                                // pass the property-name pointer
            emitter.instruction("ldr x2, [sp, #8]");                            // pass its byte length
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");               // recover the receiver after declared-property dispatch missed
            abi::emit_call_label(emitter, super::dynamic_properties::SLOT_HELPER);
            emitter.instruction("test rax, rax");                               // does the layout permit a property hash
            emitter.instruction(&format!("jz {fail}"));                         // no hash storage
            emitter.instruction("mov QWORD PTR [rbp - 40], rax");               // keep the hash-slot address across the runtime calls
            emitter.instruction("mov rdi, QWORD PTR [rax]");                    // load the current property hash
            emitter.instruction("test rdi, rdi");                               // was a hash allocated
            emitter.instruction(&format!("jz {fail}"));                         // an unallocated hash holds nothing
            emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                // recover the property-name pointer
            emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");               // recover its byte length
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction("test r8, r8");                                 // does the hash hold the key
            emitter.instruction(&format!("jz {fail}"));                         // an absent key leaves eval to handle the name
            emitter.instruction("mov rax, QWORD PTR [rbp - 40]");               // recover the hash-slot address
            emitter.instruction("mov rdi, QWORD PTR [rax]");                    // pass the table to the copy-on-write split
            abi::emit_call_label(emitter, "__rt_hash_ensure_unique");
            emitter.instruction("mov r11, QWORD PTR [rbp - 40]");               // recover the hash-slot address
            emitter.instruction("mov QWORD PTR [r11], rax");                    // publish the unique table before releasing the entry
            emitter.instruction("mov rdi, rax");                                // pass the unique table
            emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                // pass the property-name pointer
            emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");               // pass its byte length
        }
    }
    abi::emit_call_label(emitter, "__rt_hash_unset");
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 1);
    abi::emit_jump(emitter, done);
}

/// Detaches one typed slot's payload before releasing its old heap owner.
fn emit_unset_slot(emitter: &mut Emitter, slot: &EvalPropertySlot) {
    let (receiver, marker, payload) = match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [sp, #16]");                           // recover the live receiver selected by property dispatch
            ("x9", "x10", "x0")
        }
        Arch::X86_64 => {
            emitter.instruction("mov r11, QWORD PTR [rbp - 24]");               // recover the live receiver selected by property dispatch
            ("r11", "r10", "rax")
        }
    };
    abi::emit_load_from_address(emitter, payload, receiver, slot.offset);
    abi::emit_load_int_immediate(emitter, marker, 0);
    abi::emit_store_to_address(emitter, marker, receiver, slot.offset);
    abi::emit_load_int_immediate(emitter, marker, UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    abi::emit_store_to_address(emitter, marker, receiver, slot.offset + 8);
    if slot.ty == PhpType::Str {
        abi::emit_call_label(emitter, "__rt_decref_any");
    } else {
        abi::emit_decref_if_refcounted(emitter, &slot.ty);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Each target emits the native marker update before releasing an object property payload.
    #[test]
    fn typed_unset_marks_storage_before_releasing_its_owner() {
        let tokens = crate::lexer::tokenize("<?php class UnsetStorage { public object $value; }").unwrap();
        let program = crate::parser::parse(&tokens).unwrap();
        let checked = crate::types::check(&program).unwrap();
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut module = Module::new(target);
            module.class_infos.insert("UnsetStorage".into(), checked.classes["UnsetStorage"].clone());
            let slots = collect_eval_property_slots(&module);
            let mut emitter = Emitter::new(target);
            emit_property_unset_helper(&module, &mut emitter, &mut DataSection::new(), &slots);
            let asm = emitter.output();
            assert!(asm.contains(&target.extern_symbol("__elephc_eval_value_typed_property_unset_v2")), "{name}");
            let release = asm.find("__rt_decref_object").unwrap();
            let store = if target.arch == Arch::AArch64 { "str x10, [x9, #16]" } else { "mov QWORD PTR [r11 + 16], r10" };
            assert!(asm.find(store).is_some_and(|marker| marker < release), "{name}");
        }
    }
}
