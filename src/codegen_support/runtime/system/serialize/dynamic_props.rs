//! Purpose:
//! Emits the part of `serialize()` that writes the properties an object gained at run time.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::serialize`, from the default property walk and
//!   from the `__sleep()` name lookup.
//!
//! Key details:
//! - A class with run-time properties, `stdClass` included, keeps them in a hash whose pointer
//!   is the last word of the object payload. The declared property table does not list them.
//! - Their keys carry no visibility prefix, and a numeric name is still written as a string.

use super::emit_serialize_ins as ins;
use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_object_dynamic_hash`: the run-time property hash of an object, or null.
///
/// Input and output use the target's integer result register; only scratch registers change.
pub(super) fn emit_dynamic_hash(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let (class, table) = if arm { ("x10", "x11") } else { ("r10", "r11") };
    emitter.blank();
    emitter.comment("--- runtime: object_dynamic_hash (run-time property hash or null) ---");
    emitter.label_global("__rt_object_dynamic_hash");
    ins(emitter, "ldr x10, [x0]", "mov r10, QWORD PTR [rax]");
    abi::emit_symbol_address(emitter, table, "_class_object_dynamic_prop_flags");
    ins(emitter, "ldr x11, [x11, x10, lsl #3]", "mov r11, QWORD PTR [r11 + r10 * 8]");
    if arm {
        emitter.instruction("cbz x11, __rt_object_dynamic_hash_none");          // this class reserves no run-time properties
    } else {
        emitter.instruction("test r11, r11");                                   // does this class reserve run-time properties?
        emitter.instruction("jz __rt_object_dynamic_hash_none");                // no: there is no hash to read
    }
    abi::emit_symbol_address(emitter, table, "_class_object_payload_sizes");
    ins(emitter, &format!("ldr {table}, [{table}, {class}, lsl #3]"), "mov r11, QWORD PTR [r11 + r10 * 8]");
    ins(emitter, "sub x11, x11, #8", "sub r11, 8");
    ins(emitter, "ldr x0, [x0, x11]", "mov rax, QWORD PTR [rax + r11]");
    emitter.instruction("ret");                                                 // return the hash, null until a property is added
    emitter.label("__rt_object_dynamic_hash_none");
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
    emitter.instruction("ret");                                                 // return no hash
}

/// Adds the run-time properties of the object in `object` to the count in the result register.
/// `spare` is a frame slot free at this point; both are complete memory operands.
pub(super) fn emit_add_count(emitter: &mut Emitter, object: &str, spare: &str) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("str x0, {spare}"));                       // keep the declared-property count
        emitter.instruction(&format!("ldr x0, {object}"));                      // reload the object pointer
        emitter.instruction("bl __rt_object_dynamic_hash");                     // x0 = run-time property hash
        emitter.instruction("cbz x0, __rt_serialize_object_no_dynamic");        // nothing to add without a hash
        emitter.instruction("bl __rt_hash_count");                              // x0 = number of run-time properties
        emitter.label("__rt_serialize_object_no_dynamic");
        emitter.instruction(&format!("ldr x9, {spare}"));                       // reload the declared-property count
        emitter.instruction("add x0, x0, x9");                                  // both kinds belong to the object
    } else {
        emitter.instruction(&format!("mov {spare}, rax"));                      // keep the declared-property count
        emitter.instruction(&format!("mov rax, {object}"));                     // reload the object pointer
        emitter.instruction("call __rt_object_dynamic_hash");                   // rax = run-time property hash
        emitter.instruction("test rax, rax");                                   // is there a hash?
        emitter.instruction("jz __rt_serialize_object_no_dynamic");             // nothing to add without one
        emitter.instruction("mov rdi, rax");                                    // hash count argument
        emitter.instruction("call __rt_hash_count");                            // rax = number of run-time properties
        emitter.label("__rt_serialize_object_no_dynamic");
        emitter.instruction(&format!("add rax, {spare}"));                      // both kinds belong to the object
    }
}

/// Appends the run-time properties of the object in `object`, after the declared ones.
pub(super) fn emit_entries(emitter: &mut Emitter, object: &str) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("ldr x0, {object}"));                      // reload the object pointer
        emitter.instruction("bl __rt_object_dynamic_hash");                     // read it now: a hook may have replaced the hash
        emitter.instruction("cbz x0, __rt_serialize_object_dynamic_done");      // no run-time property
        emitter.instruction("mov x1, #1");                                      // property names are always strings
        emitter.instruction("bl __rt_serialize_hash_entries");                  // append every key and value
    } else {
        emitter.instruction(&format!("mov rax, {object}"));                     // reload the object pointer
        emitter.instruction("call __rt_object_dynamic_hash");                   // read it now: a hook may have replaced the hash
        emitter.instruction("test rax, rax");                                   // is there a hash?
        emitter.instruction("jz __rt_serialize_object_dynamic_done");           // no run-time property
        emitter.instruction("mov esi, 1");                                      // property names are always strings
        emitter.instruction("call __rt_serialize_hash_entries");                // append every key and value
    }
    emitter.label("__rt_serialize_object_dynamic_done");
}

/// Looks for a `__sleep()` name among the run-time properties and appends it, leaving 1 in the
/// result register and jumping to `done`. Falls through when the object has no such property.
/// The operands are frame slots: the object, the name pointer and the name length.
pub(super) fn emit_named(emitter: &mut Emitter, object: &str, name: &str, len: &str, done: &str) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("ldr x0, {object}"));                      // reload the object pointer
        emitter.instruction("bl __rt_object_dynamic_hash");                     // x0 = run-time property hash
        emitter.instruction("cbz x0, __rt_serialize_named_prop_unknown");       // no run-time property
        emitter.instruction(&format!("ldr x1, {name}"));                        // target name pointer
        emitter.instruction(&format!("ldr x2, {len}"));                         // target name length
        emitter.instruction("bl __rt_hash_get");                                // x0=found x1=low x2=high x3=tag
        emitter.instruction("cbz x0, __rt_serialize_named_prop_unknown");       // the name is not a property
        emitter.instruction("stp x1, x2, [sp, #-32]!");                         // keep the value across the key
        emitter.instruction("str x3, [sp, #16]");                               // keep its runtime tag
        emitter.instruction("str x4, [sp, #24]");                               // keep the entry address
        emitter.instruction("ldr x0, [x29, #-56]");                             // target name pointer, from the frame pointer
        emitter.instruction("ldr x1, [x29, #-48]");                             // target name length, from the frame pointer
        emitter.instruction("bl __rt_serialize_pstr");                          // append the s:len:"name"; key
        // -- a reference written earlier stands for the value, as in the property walk --
        emitter.instruction("ldr x9, [sp, #24]");                               // matching entry
        emitter.instruction("ldr x10, [x9, #40]");                              // its own tag, which the lookup looked through
        emitter.instruction("cmp x10, #11");                                    // is the property bound by reference?
        emitter.instruction("b.ne __rt_serialize_named_dynamic_value");         // ordinary entries hold their value
        emitter.instruction("ldr x0, [x9, #24]");                               // reference cell
        emitter.instruction("bl __rt_serialize_ref");                           // write R:<index>; when it was already serialized
        emitter.instruction("cbz x0, __rt_serialize_named_dynamic_value");      // first occurrence: write the value
        emitter.instruction("add sp, sp, #32");                                 // drop the saved value
        emitter.instruction("b __rt_serialize_named_dynamic_written");          // the back-reference stands for it
        emitter.label("__rt_serialize_named_dynamic_value");
        emitter.instruction("ldr x0, [sp, #16]");                               // value tag
        emitter.instruction("ldp x1, x2, [sp], #32");                           // value payload words
        emitter.instruction("bl __rt_serialize_value");                         // append the serialized value
        emitter.label("__rt_serialize_named_dynamic_written");
        emitter.instruction("mov x0, #1");                                      // report one property written
        emitter.instruction(&format!("b {done}"));                              // stop after the matching property
    } else {
        emitter.instruction(&format!("mov rax, {object}"));                     // reload the object pointer
        emitter.instruction("call __rt_object_dynamic_hash");                   // rax = run-time property hash
        emitter.instruction("test rax, rax");                                   // is there a hash?
        emitter.instruction("jz __rt_serialize_named_prop_unknown");            // no run-time property
        emitter.instruction("mov rdi, rax");                                    // hash to search
        emitter.instruction(&format!("mov rsi, {name}"));                       // target name pointer
        emitter.instruction(&format!("mov rdx, {len}"));                        // target name length
        emitter.instruction("call __rt_hash_get");                              // rax=found rdi=low rsi=high rcx=tag
        emitter.instruction("test rax, rax");                                   // is the name a property?
        emitter.instruction("jz __rt_serialize_named_prop_unknown");            // no: report nothing written
        emitter.instruction("sub rsp, 32");                                     // room for the value across the key
        emitter.instruction("mov QWORD PTR [rsp], rdi");                        // keep the value low payload word
        emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                    // keep the value high payload word
        emitter.instruction("mov QWORD PTR [rsp + 16], rcx");                   // keep its runtime tag
        emitter.instruction("mov QWORD PTR [rsp + 24], r8");                    // keep the entry address
        emitter.instruction(&format!("mov rdi, {name}"));                       // target name pointer
        emitter.instruction(&format!("mov rsi, {len}"));                        // target name length
        emitter.instruction("call __rt_serialize_pstr");                        // append the s:len:"name"; key
        // -- a reference written earlier stands for the value, as in the property walk --
        emitter.instruction("mov r9, QWORD PTR [rsp + 24]");                    // matching entry
        emitter.instruction("cmp QWORD PTR [r9 + 40], 11");                     // is the property bound by reference?
        emitter.instruction("jne __rt_serialize_named_dynamic_value");          // ordinary entries hold their value
        emitter.instruction("mov rax, QWORD PTR [r9 + 24]");                    // reference cell
        emitter.instruction("call __rt_serialize_ref");                         // write R:<index>; when it was already serialized
        emitter.instruction("test rax, rax");                                   // was the back-reference written?
        emitter.instruction("jnz __rt_serialize_named_dynamic_written");        // it stands for the value
        emitter.label("__rt_serialize_named_dynamic_value");
        emitter.instruction("mov rsi, QWORD PTR [rsp]");                        // value low payload word
        emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                    // value high payload word
        emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");                   // value tag
        emitter.instruction("call __rt_serialize_value");                       // append the serialized value
        emitter.label("__rt_serialize_named_dynamic_written");
        emitter.instruction("add rsp, 32");                                     // drop the saved value
        emitter.instruction("mov eax, 1");                                      // report one property written
        emitter.instruction(&format!("jmp {done}"));                            // stop after the matching property
    }
    emitter.label("__rt_serialize_named_prop_unknown");
}
