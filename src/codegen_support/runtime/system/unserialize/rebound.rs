//! Purpose:
//! Records what a repeated key leaves in its place, so `R:` and `r:` indices read the place
//! they name, as PHP does, instead of the value first decoded there.
//!
//! Called from:
//! - `__rt_unser_store_rebind` and `__rt_unser_prop_cell` (`__rt_unser_note_rebind`).
//! - The registry reads of the recursive decoders (`__rt_unser_resolve`).
//!
//! Key details:
//! - PHP numbers places, not values: replacing an entry that only referenced another value
//!   leaves that value's index alone. The home record of an index names its place.
//! - `_unser_rebound` maps a container index to a table of key => current content, so
//!   neither side scans the registry. It belongs to one context
//!   (`__rt_unserialize_begin`/`_end`).
//! - The decoder publishes the place it is storing in as `_unser_place_*`.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_unser_note_rebind` and `__rt_unser_resolve` for the current target.
pub(super) fn emit(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_note_aarch64(emitter);
            emit_resolve_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_note_x86_64(emitter);
            emit_resolve_x86_64(emitter);
        }
    }
}

/// Emits the AArch64 record: the published place now holds x0.
///
/// Clobbers the caller-saved registers.
fn emit_note_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize records a rebound place ---");
    emitter.label_global("__rt_unser_note_rebind");
    emitter.instruction("sub sp, sp, #48");                                     // new content, child table and frame record
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save the frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the frame
    emitter.instruction("str x0, [sp]");                                        // keep the new content
    abi::emit_load_symbol_to_reg(emitter, "x9", "_unser_rebound", 0);
    emitter.instruction("cbnz x9, __rt_unser_note_rebind_outer");               // a place was rebound already
    emitter.instruction("mov x0, #8");                                          // initial capacity
    emitter.instruction("mov x1, #5");                                          // values are the per-container tables
    abi::emit_call_label(emitter, "__rt_hash_new");
    abi::emit_store_reg_to_symbol(emitter, "x0", "_unser_rebound", 0);
    emitter.label("__rt_unser_note_rebind_outer");
    abi::emit_load_symbol_to_reg(emitter, "x0", "_unser_rebound", 0);
    abi::emit_load_symbol_to_reg(emitter, "x1", "_unser_place_container", 0);
    emitter.instruction("mov x2, #-1");                                         // integer key: the container's index
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("cbnz x0, __rt_unser_note_rebind_found");               // this container has a table
    emitter.instruction("mov x0, #8");                                          // initial capacity
    emitter.instruction("mov x1, #0");                                          // values are plain addresses
    abi::emit_call_label(emitter, "__rt_hash_new");
    emitter.instruction("str x0, [sp, #8]");                                    // keep the new table
    abi::emit_load_symbol_to_reg(emitter, "x0", "_unser_rebound", 0);
    abi::emit_load_symbol_to_reg(emitter, "x1", "_unser_place_container", 0);
    emitter.instruction("mov x2, #-1");                                         // integer key
    emitter.instruction("ldr x3, [sp, #8]");                                    // the outer table takes ownership of it
    emitter.instruction("mov x4, #0");                                          // no high word
    emitter.instruction("mov x5, #5");                                          // value tag = associative array
    abi::emit_call_label(emitter, "__rt_hash_set");
    abi::emit_store_reg_to_symbol(emitter, "x0", "_unser_rebound", 0);
    emitter.instruction("ldr x1, [sp, #8]");                                    // the container's table
    emitter.label("__rt_unser_note_rebind_found");
    emitter.instruction("mov x0, x1");                                          // the container's table
    abi::emit_load_symbol_to_reg(emitter, "x1", "_unser_place_key", 0);
    abi::emit_load_symbol_to_reg(emitter, "x2", "_unser_place_key_hi", 0);
    emitter.instruction("ldr x3, [sp]");                                        // what the place holds now
    emitter.instruction("mov x4, #0");                                          // no high word
    emitter.instruction("mov x5, #0");                                          // value tag = int
    abi::emit_call_label(emitter, "__rt_hash_set");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // later R: and r: read the new content
}

/// Emits the AArch64 read of index x1, registered as x0: returns in x0 what its place
/// holds now.
fn emit_resolve_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize reads the place an index names ---");
    emitter.label_global("__rt_unser_resolve");
    abi::emit_load_symbol_to_reg(emitter, "x9", "_unser_rebound", 0);
    emitter.instruction("cbnz x9, __rt_unser_resolve_place");                   // was any place rebound?
    emitter.instruction("ret");                                                 // no: the registered value is current
    emitter.label("__rt_unser_resolve_place");
    emitter.instruction("sub sp, sp, #48");                                     // content, home record and frame record
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save the frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the frame
    emitter.instruction("str x0, [sp]");                                        // the registered value
    abi::emit_symbol_address(emitter, "x9", "_unser_homes_ptr");
    emitter.instruction("ldr x9, [x9]");                                        // current homes buffer
    emitter.instruction("add x9, x9, x1, lsl #5");                              // home record of the named value
    emitter.instruction("str x9, [sp, #8]");                                    // keep it
    emitter.instruction("ldr x10, [x9]");                                       // the input it was read from
    emitter.instruction("cbz x10, __rt_unser_resolve_keep");                    // a root has no place
    abi::emit_load_symbol_to_reg(emitter, "x0", "_unser_rebound", 0);
    emitter.instruction("ldr x9, [sp, #8]");                                    // home record: the symbol load borrowed x9
    emitter.instruction("ldr x1, [x9, #8]");                                    // its container
    emitter.instruction("mov x2, #-1");                                         // integer key
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("cbz x0, __rt_unser_resolve_keep");                     // nothing was rebound in that container
    emitter.instruction("mov x0, x1");                                          // the container's table
    emitter.instruction("ldr x9, [sp, #8]");                                    // home record
    emitter.instruction("ldp x1, x2, [x9, #16]");                               // key of the place
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("cbz x0, __rt_unser_resolve_keep");                     // this place was not rebound
    emitter.instruction("mov x0, x1");                                          // what the place holds now
    emitter.instruction("b __rt_unser_resolve_out");                            // return it
    emitter.label("__rt_unser_resolve_keep");
    emitter.instruction("ldr x0, [sp]");                                        // the registered value is current
    emitter.label("__rt_unser_resolve_out");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return x0
}

/// Emits the x86_64 record: the published place now holds rax.
///
/// Clobbers the caller-saved registers.
fn emit_note_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize records a rebound place ---");
    emitter.label_global("__rt_unser_note_rebind");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 16");                                         // new content and child table
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the new content
    emitter.instruction("cmp QWORD PTR [rip + _unser_rebound], 0");             // was a place rebound already?
    emitter.instruction("jne __rt_unser_note_rebind_outer");                    // then the table exists
    emitter.instruction("mov rdi, 8");                                          // initial capacity
    emitter.instruction("mov rsi, 5");                                          // values are the per-container tables
    abi::emit_call_label(emitter, "__rt_hash_new");
    abi::emit_store_reg_to_symbol(emitter, "rax", "_unser_rebound", 0);
    emitter.label("__rt_unser_note_rebind_outer");
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_unser_rebound", 0);
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_unser_place_container", 0);
    emitter.instruction("mov rdx, -1");                                         // integer key: the container's index
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("test rax, rax");                                       // does this container have a table?
    emitter.instruction("jnz __rt_unser_note_rebind_found");                    // yes
    emitter.instruction("mov rdi, 8");                                          // initial capacity
    emitter.instruction("xor esi, esi");                                        // values are plain addresses
    abi::emit_call_label(emitter, "__rt_hash_new");
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // keep the new table
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_unser_rebound", 0);
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_unser_place_container", 0);
    emitter.instruction("mov rdx, -1");                                         // integer key
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // the outer table takes ownership of it
    emitter.instruction("xor r8d, r8d");                                        // no high word
    emitter.instruction("mov r9d, 5");                                          // value tag = associative array
    abi::emit_call_label(emitter, "__rt_hash_set");
    abi::emit_store_reg_to_symbol(emitter, "rax", "_unser_rebound", 0);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // the container's table
    emitter.label("__rt_unser_note_rebind_found");
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_unser_place_key", 0);
    abi::emit_load_symbol_to_reg(emitter, "rdx", "_unser_place_key_hi", 0);
    emitter.instruction("mov rcx, QWORD PTR [rbp - 8]");                        // what the place holds now
    emitter.instruction("xor r8d, r8d");                                        // no high word
    emitter.instruction("xor r9d, r9d");                                        // value tag = int
    abi::emit_call_label(emitter, "__rt_hash_set");
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // later R: and r: read the new content
}

/// Emits the x86_64 read of index rsi, registered as rax: returns in rax what its place
/// holds now.
fn emit_resolve_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize reads the place an index names ---");
    emitter.label_global("__rt_unser_resolve");
    emitter.instruction("cmp QWORD PTR [rip + _unser_rebound], 0");             // was any place rebound?
    emitter.instruction("jne __rt_unser_resolve_place");                        // look this one up
    emitter.instruction("ret");                                                 // no: the registered value is current
    emitter.label("__rt_unser_resolve_place");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 16");                                         // content and home record
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // the registered value
    abi::emit_symbol_address(emitter, "r8", "_unser_homes_ptr");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // current homes buffer
    emitter.instruction("shl rsi, 5");                                          // home record offset of the named value
    emitter.instruction("add r8, rsi");                                         // address of the record
    emitter.instruction("mov QWORD PTR [rbp - 16], r8");                        // keep it
    emitter.instruction("cmp QWORD PTR [r8], 0");                               // was it read from a place?
    emitter.instruction("je __rt_unser_resolve_keep");                          // a root has none
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_unser_rebound", 0);
    emitter.instruction("mov rsi, QWORD PTR [r8 + 8]");                         // its container
    emitter.instruction("mov rdx, -1");                                         // integer key
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("test rax, rax");                                       // was anything rebound in that container?
    emitter.instruction("jz __rt_unser_resolve_keep");                          // no
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // home record
    emitter.instruction("mov rsi, QWORD PTR [r8 + 16]");                        // key of the place
    emitter.instruction("mov rdx, QWORD PTR [r8 + 24]");                        // its high word
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("test rax, rax");                                       // was this place rebound?
    emitter.instruction("jz __rt_unser_resolve_keep");                          // no
    emitter.instruction("mov rax, rdi");                                        // what the place holds now
    emitter.instruction("jmp __rt_unser_resolve_out");                          // return it
    emitter.label("__rt_unser_resolve_keep");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the registered value is current
    emitter.label("__rt_unser_resolve_out");
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // return rax
}
