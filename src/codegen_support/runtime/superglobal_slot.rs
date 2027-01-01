//! Purpose:
//! Emits `__rt_superglobal_slot`, which returns the hash slot of a `--web` request superglobal
//! that the program may also bind by reference and that is therefore held in a boxed cell.
//!
//! Called from:
//! - `crate::codegen::lower_inst` global loads, stores and reference fetches.
//!
//! Key details:
//! - The symbol holds a Mixed cell; its payload word is the hash every typed access uses.
//! - A by-reference callee may leave an indexed array or a shared cell behind, so the helper
//!   publishes a private cell holding a hash before handing out the slot.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the helper. Argument: the symbol address. Result: the address of the hash slot.
pub(crate) fn emit_superglobal_slot(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: superglobal_slot ---");
    emitter.label_global("__rt_superglobal_slot");
    let arm = emitter.target.arch == Arch::AArch64;
    let arg = abi::int_arg_reg_name(emitter.target, 0);
    let result = abi::int_result_reg(emitter);
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, arg, 8);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_superglobal_slot_fresh");
    abi::store_at_offset(emitter, result, 16);
    if arm {
        emitter.instruction("ldr x9, [x0]");                                    // read the runtime tag of the cell
        emitter.instruction("cmp x9, #4");                                      // did a callee assign an indexed array?
        emitter.instruction("b.eq __rt_superglobal_slot_indexed");              // indexed storage must become a hash
        emitter.instruction("cmp x9, #7");                                      // did eval() write back a box around the box?
        emitter.instruction("b.eq __rt_superglobal_slot_nested");               // look through it for the array
        emitter.instruction("cmp x9, #5");                                      // is the payload a hash?
        emitter.instruction("b.ne __rt_superglobal_slot_refuse");               // nothing else fits this storage
        emitter.instruction("ldr w9, [x0, #-12]");                              // read the cell's owner count
        emitter.instruction("cmp w9, #1");                                      // is the symbol its only owner?
        emitter.instruction("b.ls __rt_superglobal_slot_done");                 // a private hash cell is used in place
        emitter.instruction("ldr x0, [x0, #8]");                                // borrow the shared hash
    } else {
        emitter.instruction("mov r10, QWORD PTR [rax]");                        // read the runtime tag of the cell
        emitter.instruction("cmp r10, 4");                                      // did a callee assign an indexed array?
        emitter.instruction("je __rt_superglobal_slot_indexed");                // indexed storage must become a hash
        emitter.instruction("cmp r10, 7");                                      // did eval() write back a box around the box?
        emitter.instruction("je __rt_superglobal_slot_nested");                 // look through it for the array
        emitter.instruction("cmp r10, 5");                                      // is the payload a hash?
        emitter.instruction("jne __rt_superglobal_slot_refuse");                // nothing else fits this storage
        emitter.instruction("cmp DWORD PTR [rax - 12], 1");                     // is the symbol the cell's only owner?
        emitter.instruction("jbe __rt_superglobal_slot_done");                  // a private hash cell is used in place
        emitter.instruction("mov rax, QWORD PTR [rax + 8]");                    // borrow the shared hash
    }
    abi::emit_call_label(emitter, "__rt_incref");
    abi::emit_jump(emitter, "__rt_superglobal_slot_box");

    emitter.label("__rt_superglobal_slot_nested");
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    if arm {
        emitter.instruction("cmp x0, #4");                                      // is the innermost value an indexed array?
        emitter.instruction("b.eq __rt_superglobal_slot_nested_indexed");       // convert it like a direct one
        emitter.instruction("cmp x0, #5");                                      // is the innermost value a hash?
        emitter.instruction("b.ne __rt_superglobal_slot_refuse");               // nothing else fits this storage
        emitter.instruction("mov x0, x1");                                      // borrow the innermost hash
    } else {
        emitter.instruction("cmp rax, 4");                                      // is the innermost value an indexed array?
        emitter.instruction("je __rt_superglobal_slot_nested_indexed");         // convert it like a direct one
        emitter.instruction("cmp rax, 5");                                      // is the innermost value a hash?
        emitter.instruction("jne __rt_superglobal_slot_refuse");                // nothing else fits this storage
        emitter.instruction("mov rax, rdi");                                    // borrow the innermost hash
    }
    abi::emit_call_label(emitter, "__rt_incref");
    abi::emit_jump(emitter, "__rt_superglobal_slot_box");

    emitter.label("__rt_superglobal_slot_nested_indexed");
    if arm {
        emitter.instruction("mov x0, x1");                                      // pass the indexed array to the converter
    }
    abi::emit_call_label(emitter, "__rt_array_to_hash");
    abi::emit_jump(emitter, "__rt_superglobal_slot_box");

    emitter.label("__rt_superglobal_slot_indexed");
    if arm {
        emitter.instruction("ldr x0, [x0, #8]");                                // pass the indexed array to the converter
    } else {
        emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                    // pass the indexed array to the converter
    }
    abi::emit_call_label(emitter, "__rt_array_to_hash");
    abi::emit_jump(emitter, "__rt_superglobal_slot_box");

    emitter.label("__rt_superglobal_slot_fresh");
    abi::emit_load_int_immediate(emitter, arg, 8);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), 7);
    abi::emit_call_label(emitter, "__rt_hash_new");
    abi::emit_load_int_immediate(emitter, abi::secondary_scratch_reg(emitter), 0);
    abi::store_at_offset(emitter, abi::secondary_scratch_reg(emitter), 16);

    // -- publish a private cell before retiring the one it replaces --
    emitter.label("__rt_superglobal_slot_box");
    crate::codegen_support::value_boxing::emit_box_current_owned_value_as_mixed(
        emitter,
        &crate::superglobals::superglobal_type(),
    );
    abi::load_at_offset(emitter, abi::symbol_scratch_reg(emitter), 8);
    abi::emit_store_to_address(emitter, result, abi::symbol_scratch_reg(emitter), 0);
    abi::load_at_offset(emitter, result, 16);
    abi::emit_call_label(emitter, "__rt_decref_mixed");

    emitter.label("__rt_superglobal_slot_done");
    abi::load_at_offset(emitter, result, 8);
    abi::emit_load_from_address(emitter, result, result, 0);
    if arm {
        emitter.instruction("add x0, x0, #8");                                  // step over the tag to the hash word
    } else {
        emitter.instruction("add rax, 8");                                      // step over the tag to the hash word
    }
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);

    emitter.label("__rt_superglobal_slot_refuse");
    if arm {
        emitter.instruction("mov x0, #2");                                      // stderr file descriptor
        abi::emit_symbol_address(emitter, "x1", "_superglobal_array_msg");
        emitter.instruction("mov x2, #58");                                     // length of the diagnostic
        emitter.syscall(4);
        emitter.instruction("mov x0, #1");                                      // non-zero failure status
        emitter.syscall(1);
    } else {
        emitter.instruction("mov edi, 2");                                      // stderr file descriptor
        abi::emit_symbol_address(emitter, "rsi", "_superglobal_array_msg");
        emitter.instruction("mov edx, 58");                                     // length of the diagnostic
        emitter.instruction("mov eax, 1");                                      // Linux write syscall number
        emitter.instruction("syscall");                                         // report the refused value
        emitter.instruction("mov edi, 1");                                      // non-zero failure status
        emitter.instruction("mov eax, 60");                                     // Linux exit syscall number
        emitter.instruction("syscall");                                         // stop before the storage is misread
    }
}
