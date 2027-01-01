//! Purpose:
//! Emits the identity map `serialize()` looks up to write `r:` and `R:` back-references.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::serialize`, for objects and reference cells.
//!
//! Key details:
//! - `_ser_obj_map` holds a runtime hash from an object or cell address to its reference index,
//!   allocated on the first record. It grows with the payload, so no size loses a relationship,
//!   and its memory counts towards `memory_limit`.
//! - Index 0 is never assigned, so a stored 0 means the address is not recorded.
//! - The public `serialize()` entry releases the map and reinstates the enclosing call's one.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_ser_map_get`, `__rt_ser_map_put` and `__rt_ser_map_remove`.
///
/// `get` takes an address in the first integer result register and returns its index, 0 when it
/// is not recorded. `put` takes the address and the index in the first two argument registers of
/// the runtime ABI (x0, x1 / rdi, rsi). `remove` takes a recorded address in the first integer
/// result register and frees its slot, so a record that only lasts while its array is written
/// does not grow the map.
pub(super) fn emit(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: serialize identity map ---");
    emitter.label_global("__rt_ser_map_get");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // save frame pointer and return address
        emitter.instruction("mov x29, sp");                                     // establish the lookup frame
        emitter.instruction("mov x1, x0");                                      // the address is an integer key
        abi::emit_load_symbol_to_reg(emitter, "x0", "_ser_obj_map", 0);
        emitter.instruction("mov x2, #-1");                                     // integer key marker
        emitter.instruction("cbz x0, __rt_ser_map_get_done");                   // nothing recorded yet: index 0
        emitter.instruction("bl __rt_hash_get");                                // x0 = found, x1 = index
        emitter.instruction("cmp x0, #0");                                      // was the address recorded?
        emitter.instruction("csel x0, x1, xzr, ne");                            // its index, else 0
        emitter.label("__rt_ser_map_get_done");
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore frame pointer and return address
    } else {
        emitter.instruction("push rbp");                                        // save the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the lookup frame
        emitter.instruction("mov rsi, rax");                                    // the address is an integer key
        abi::emit_load_symbol_to_reg(emitter, "rdi", "_ser_obj_map", 0);
        emitter.instruction("mov rdx, -1");                                     // integer key marker
        emitter.instruction("xor eax, eax");                                    // nothing recorded yet: index 0
        emitter.instruction("test rdi, rdi");                                   // is there a map?
        emitter.instruction("jz __rt_ser_map_get_done");                        // no: the address is unknown
        emitter.instruction("call __rt_hash_get");                              // rax = found, rdi = index
        emitter.instruction("test rax, rax");                                   // was the address recorded?
        emitter.instruction("cmovnz rax, rdi");                                 // its index, else 0
        emitter.label("__rt_ser_map_get_done");
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
    }
    emitter.instruction("ret");                                                 // return the recorded index

    emitter.label_global("__rt_ser_map_put");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("stp x29, x30, [sp, #-32]!");                       // save frame pointer and return address
        emitter.instruction("mov x29, sp");                                     // establish the record frame
        emitter.instruction("stp x0, x1, [sp, #16]");                           // keep the address and its index
        abi::emit_load_symbol_to_reg(emitter, "x0", "_ser_obj_map", 0);
        emitter.instruction("cbnz x0, __rt_ser_map_put_ready");                 // the map exists
        emitter.instruction("mov x0, #16");                                     // initial entries
        emitter.instruction("mov x1, #0");                                      // integer values
        emitter.instruction("bl __rt_hash_new");                                // x0 = the new map
        emitter.label("__rt_ser_map_put_ready");
        emitter.instruction("ldp x1, x3, [sp, #16]");                           // key = address, value = index
        emitter.instruction("mov x2, #-1");                                     // integer key marker
        emitter.instruction("mov x4, #0");                                      // no high payload word
        emitter.instruction("mov x5, #0");                                      // integer value tag
        emitter.instruction("bl __rt_hash_set");                                // x0 = the map, moved when it grew
        abi::emit_store_reg_to_symbol(emitter, "x0", "_ser_obj_map", 0);
        emitter.instruction("ldp x29, x30, [sp], #32");                         // restore frame pointer and return address
    } else {
        emitter.instruction("push rbp");                                        // save the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the record frame
        emitter.instruction("sub rsp, 16");                                     // room for the address and its index
        emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                    // keep the address
        emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                   // keep its index
        abi::emit_load_symbol_to_reg(emitter, "rax", "_ser_obj_map", 0);
        emitter.instruction("test rax, rax");                                   // is there a map?
        emitter.instruction("jnz __rt_ser_map_put_ready");                      // the map exists
        emitter.instruction("mov rdi, 16");                                     // initial entries
        emitter.instruction("xor esi, esi");                                    // integer values
        emitter.instruction("call __rt_hash_new");                              // rax = the new map
        emitter.label("__rt_ser_map_put_ready");
        emitter.instruction("mov rdi, rax");                                    // map to write
        emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                    // key = address
        emitter.instruction("mov rdx, -1");                                     // integer key marker
        emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                   // value = index
        emitter.instruction("xor r8d, r8d");                                    // no high payload word
        emitter.instruction("xor r9d, r9d");                                    // integer value tag
        emitter.instruction("call __rt_hash_set");                              // rax = the map, moved when it grew
        abi::emit_store_reg_to_symbol(emitter, "rax", "_ser_obj_map", 0);
        emitter.instruction("leave");                                           // drop the record frame
    }
    emitter.instruction("ret");                                                 // the address is recorded

    emitter.label_global("__rt_ser_map_remove");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("mov x1, x0");                                      // the address is an integer key
        abi::emit_load_symbol_to_reg(emitter, "x0", "_ser_obj_map", 0);
        emitter.instruction("mov x2, #-1");                                     // integer key marker
        emitter.instruction("b __rt_hash_unset");                               // the map is private and never moves here
    } else {
        emitter.instruction("mov rsi, rax");                                    // the address is an integer key
        abi::emit_load_symbol_to_reg(emitter, "rdi", "_ser_obj_map", 0);
        emitter.instruction("mov rdx, -1");                                     // integer key marker
        emitter.instruction("jmp __rt_hash_unset");                             // the map is private and never moves here
    }
}
