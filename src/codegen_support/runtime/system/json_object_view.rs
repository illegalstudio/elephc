//! Purpose:
//! Emits the JSON encoder of an object whose class descriptor does not tell its properties: one
//! with dynamic properties, or with property hooks, which are read through their getters.
//!
//! Called from:
//! - `__rt_json_encode_object`, before it walks the descriptor.
//!
//! Key details:
//! - The properties are first projected as `get_object_vars()` shows them to the global scope,
//!   and the projection is encoded as an object.
//! - Getters and destructors run user code, so the scratch bytes and the JSON state are kept.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::objects::user_call_scope::{
    emit_keep_json_state, emit_keep_scratch, emit_put_json_state_back, emit_put_scratch_back,
    ScratchScope,
};

/// Emits `__rt_json_encode_view(object)`.
///
/// Input: the integer result register. Output: the string result registers, with a null pointer
/// when the class descriptor describes the object completely.
pub(crate) fn emit_json_object_view(emitter: &mut Emitter) {
    const FRAME: usize = 224;
    const OBJECT: usize = 8;
    const TEXT: usize = 24;
    const STATE: usize = 48;
    let result = abi::int_result_reg(emitter);
    let (text, length) = abi::string_result_regs(emitter);
    let scope = ScratchScope { prefix: 32, length: 40, record: 48, label: "__rt_json_view_release" };
    emitter.blank();
    emitter.comment("--- runtime: json_encode_view ---");
    emitter.label_global("__rt_json_encode_view");
    emit_branch_unless_needed(emitter, "__rt_json_view_plain");
    abi::emit_frame_prologue(emitter, FRAME);
    abi::store_at_offset(emitter, result, OBJECT);

    // -- project the properties the global scope can see --
    emit_keep_json_state(emitter, STATE);
    abi::load_at_offset(emitter, result, OBJECT);
    let (mode, class) = match emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdx", "rcx"),
    };
    abi::emit_load_int_immediate(emitter, mode, 0);
    abi::emit_load_int_immediate(emitter, class, -1);
    abi::emit_call_label(emitter, "__rt_object_to_hash");
    abi::store_at_offset(emitter, result, OBJECT);
    emit_put_json_state_back(emitter, STATE);
    let owner = if emitter.target.arch == Arch::AArch64 { "x11" } else { "r11" };
    abi::emit_frame_slot_address(emitter, owner, OBJECT);
    abi::emit_link_call_operand_owner_at_stack(emitter, owner, false, 0);

    // -- encode it at the nesting level the object has already entered --
    abi::emit_call_label(emitter, "__rt_json_depth_exit");
    abi::load_at_offset(emitter, result, OBJECT);
    abi::emit_call_label(emitter, "__rt_json_encode_stdclass");
    abi::store_at_offset(emitter, text, TEXT);
    abi::store_at_offset(emitter, length, TEXT - 8);
    abi::emit_call_label(emitter, "__rt_json_depth_enter");

    // -- release it, which may run a destructor --
    emit_keep_json_state(emitter, STATE);
    emit_keep_scratch(emitter, &scope);
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 0);
    abi::load_at_offset(emitter, result, OBJECT);
    abi::emit_call_label(emitter, "__rt_decref_any");
    emit_put_scratch_back(emitter, &scope);
    emit_put_json_state_back(emitter, STATE);
    abi::load_at_offset(emitter, text, TEXT);
    abi::load_at_offset(emitter, length, TEXT - 8);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);

    emitter.label("__rt_json_view_plain");
    abi::emit_load_int_immediate(emitter, text, 0);
    abi::emit_return(emitter);
}

/// Branches to `plain` when the class has no hooks and the object no dynamic property.
///
/// The result register survives.
fn emit_branch_unless_needed(emitter: &mut Emitter, plain: &str) {
    let needed = "__rt_json_view_needed";
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x0]");                                // load the object's class id
            if emitter.property_hooks {
                abi::emit_symbol_address(emitter, "x10", "_class_hook_rows_ptrs");
                emitter.instruction("ldr x10, [x10, x9, lsl #3]");              // find the hook rows of its class
                emitter.instruction(&format!("cbnz x10, {needed}"));            // getters answer for some properties
            }
            abi::emit_symbol_address(emitter, "x10", "_class_object_dynamic_prop_flags");
            emitter.instruction("ldr x10, [x10, x9, lsl #3]");                  // can its instances have dynamic properties?
            emitter.instruction(&format!("cbz x10, {plain}"));                  // no: the descriptor is complete
            abi::emit_symbol_address(emitter, "x10", "_class_object_payload_sizes");
            emitter.instruction("ldr x10, [x10, x9, lsl #3]");                  // the property hash is the last word
            emitter.instruction("sub x10, x10, #8");                            // find its offset
            emitter.instruction("ldr x10, [x0, x10]");                          // load the property hash
            emitter.instruction(&format!("cbz x10, {plain}"));                  // none was ever created
            emitter.instruction("ldr x10, [x10]");                              // count its entries
            emitter.instruction(&format!("cbz x10, {plain}"));                  // none is left
        }
        Arch::X86_64 => {
            emitter.instruction("mov r9, QWORD PTR [rax]");                     // load the object's class id
            if emitter.property_hooks {
                abi::emit_symbol_address(emitter, "r10", "_class_hook_rows_ptrs");
                emitter.instruction("cmp QWORD PTR [r10 + r9 * 8], 0");         // does its class have hook rows?
                emitter.instruction(&format!("jne {needed}"));                  // getters answer for some properties
            }
            abi::emit_symbol_address(emitter, "r10", "_class_object_dynamic_prop_flags");
            emitter.instruction("cmp QWORD PTR [r10 + r9 * 8], 0");             // can its instances have dynamic properties?
            emitter.instruction(&format!("je {plain}"));                        // no: the descriptor is complete
            abi::emit_symbol_address(emitter, "r10", "_class_object_payload_sizes");
            emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");           // the property hash is the last word
            emitter.instruction("mov r10, QWORD PTR [rax + r10 - 8]");          // load the property hash
            emitter.instruction("test r10, r10");                               // was one ever created?
            emitter.instruction(&format!("jz {plain}"));                        // no: the descriptor is complete
            emitter.instruction("cmp QWORD PTR [r10], 0");                      // does it have an entry?
            emitter.instruction(&format!("je {plain}"));                        // none is left
        }
    }
    emitter.label(needed);
}
