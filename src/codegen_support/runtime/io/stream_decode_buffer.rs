//! Purpose:
//! Emits the owned output buffer helpers shared by the run-time stream decoders
//! (`__rt_stream_inflate`, `__rt_stream_bunzip`) and the `php://filter` chain.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - Both helpers hand out heap blocks stamped as persisted elephc strings (heap kind 1), so a
//!   decoder can return its buffer as an owned `file_get_contents()` result without a copy.
//! - `__rt_stream_out_grow` copies with libc `memcpy` and frees the superseded block, so a
//!   decoder that doubles its capacity stays linear in the produced size.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_stream_out_alloc` and `__rt_stream_out_grow` for the active target.
///
/// `__rt_stream_out_alloc`: AArch64 `x0` / x86_64 `rax` = capacity in, owned string block out.
/// `__rt_stream_out_grow`: AArch64 `x0` = block, `x1` = bytes to keep, `x2` = new capacity;
/// x86_64 `rdi`, `rsi`, `rdx`. Returns the new block in `x0` / `rax`.
pub fn emit_stream_decode_buffer(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stream_decode_buffer_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: stream_out_alloc ---");
    emitter.label_global("__rt_stream_out_alloc");
    emitter.instruction("sub sp, sp, #16");                                     // reserve the frame record slot
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the decoder output block
    emitter.instruction("mov x9, #1");                                          // heap kind 1 = persisted elephc string
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp the block so it can be returned as an owned string
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the frame record slot
    emitter.instruction("ret");                                                 // return the stamped block

    emitter.blank();
    emitter.comment("--- runtime: stream_out_grow ---");
    emitter.label_global("__rt_stream_out_grow");
    // Frame (48 bytes): [0]=old block [8]=bytes to keep [16]=new block [32]=x29 [40]=x30
    emitter.instruction("sub sp, sp, #48");                                     // reserve the grow frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("stp x0, x1, [sp, #0]");                                // save the old block and the bytes it holds
    emitter.instruction("mov x0, x2");                                          // request the grown capacity
    emitter.instruction("bl __rt_stream_out_alloc");                            // allocate the larger stamped block
    emitter.instruction("str x0, [sp, #16]");                                   // keep the new block across the copy
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // memcpy source = old block, length = bytes to keep
    emitter.bl_c("memcpy");                                                     // move the decoded prefix into the new block
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the superseded block
    emitter.instruction("bl __rt_heap_free");                                   // release it
    emitter.instruction("ldr x0, [sp, #16]");                                   // return the grown block
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the grow frame
    emitter.instruction("ret");                                                 // return to the decoder
}

/// Emits the Linux x86_64 decoder buffer helpers.
fn emit_stream_decode_buffer_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_out_alloc ---");
    emitter.label_global("__rt_stream_out_alloc");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer and align the stack
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("call __rt_heap_alloc");                                // allocate the decoder output block
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(1))); // owned-string heap kind word with the x86_64 heap marker
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the block so it can be returned as an owned string
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the stamped block

    emitter.blank();
    emitter.comment("--- runtime: stream_out_grow ---");
    emitter.label_global("__rt_stream_out_grow");
    // Frame: [rsp+0]=old block [rsp+8]=bytes to keep [rsp+16]=new block
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve the grow spill slots, keeping 16-byte alignment
    emitter.instruction("mov QWORD PTR [rsp], rdi");                            // save the old block
    emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                        // save the bytes it holds
    emitter.instruction("mov rax, rdx");                                        // request the grown capacity
    emitter.instruction("call __rt_stream_out_alloc");                          // allocate the larger stamped block
    emitter.instruction("mov QWORD PTR [rsp + 16], rax");                       // keep the new block across the copy
    emitter.instruction("mov rdi, rax");                                        // memcpy destination = new block
    emitter.instruction("mov rsi, QWORD PTR [rsp]");                            // memcpy source = old block
    emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                        // memcpy length = bytes to keep
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("memcpy"));
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // reload the superseded block
    emitter.instruction("call __rt_heap_free");                                 // release it
    emitter.instruction("mov rax, QWORD PTR [rsp + 16]");                       // return the grown block
    emitter.instruction("add rsp, 32");                                         // release the grow spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the decoder
}
