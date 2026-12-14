//! Purpose:
//! Emits the growable staging buffer user stream filters write their output into.
//!
//! Called from:
//! - `crate::codegen_support::runtime::io::user_filter_brigade` and `user_filter`, through
//!   `__rt_stream_filter_out_reserve`, before each byte they append to the dispatch output.
//!
//! Key details:
//! - `_stream_filter_buf` is a fixed 64 KiB `.bss` block. A user filter may emit more than that
//!   in one dispatch — a pass-through filter already does for a >64 KiB `fwrite()` — and the old
//!   walk copied into it without a bound, so it overran the following globals.
//! - The helper keeps the static block as the fast path and moves to a `malloc`'d block, growing
//!   it by doubling, once a dispatch needs more. The block is a process-lifetime high-water
//!   scratch buffer, exactly like libc's stdio buffers; it is released at shutdown by
//!   `__rt_stream_filter_out_release`.
//! - `malloc`/`realloc` are used instead of the managed heap so this scratch never participates
//!   in refcount or `--heap-debug` accounting, and never appears as a PHP-visible leak.
//! - Input: `x0`/`rax` = required capacity, `x1`/`rsi` = bytes already written (used to migrate
//!   the static prefix on the first growth).
//!   Output: `x0`/`rax` = the base the caller must copy into.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Smallest heap block the buffer grows to.
const FILTER_OUT_MIN_CAPACITY: i64 = 131_072;

/// Emits `__rt_stream_filter_out_reserve` and `__rt_stream_filter_out_release`.
pub fn emit_filter_output_buffer(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_reserve_x86_64(emitter);
        emit_release_x86_64(emitter);
        return;
    }
    emit_reserve_aarch64(emitter);
    emit_release_aarch64(emitter);
}

/// AArch64 `__rt_stream_filter_out_reserve`.
fn emit_reserve_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: grow the user-filter output staging buffer ---");
    emitter.label_global("__rt_stream_filter_out_reserve");

    abi::emit_symbol_address(emitter, "x9", "_stream_filter_out_cap");
    emitter.instruction("ldr x9, [x9]");                                        // current owned capacity
    emitter.instruction("cmp x0, x9");                                          // does the request fit?
    emitter.instruction("b.ls __rt_sfor_ready");                                // the static block or the current heap block is enough

    // -- new capacity: max(required, 2 * current, FILTER_OUT_MIN_CAPACITY) --
    emitter.instruction("lsl x10, x9, #1");                                     // double the current capacity
    abi::emit_load_int_immediate(emitter, "x11", FILTER_OUT_MIN_CAPACITY);
    emitter.instruction("cmp x10, x11");                                        // is the doubling below the floor?
    emitter.instruction("csel x10, x11, x10, lo");                              // start at the floor
    emitter.instruction("cmp x10, x0");                                         // does the request exceed it?
    emitter.instruction("csel x10, x0, x10, lo");                               // honour the request verbatim

    emitter.instruction("stp x29, x30, [sp, #-48]!");                           // save linkage at [0]/[8], spills above it
    emitter.instruction("add x29, sp, #0");                                     // compute the address or sum
    emitter.instruction("str x1, [sp, #16]");                                   // bytes already written
    emitter.instruction("str x10, [sp, #24]");                                  // chosen capacity across the allocator call
    // x0-x18 are caller-saved and everything above x18 is preserved for the caller: the helper
    // must not touch x19-x28, or it would destroy the walk's staging base (x12) and cursor (x13).
    abi::emit_symbol_address(emitter, "x8", "_stream_filter_out_ptr");
    emitter.instruction("ldr x8, [x8]");                                        // current heap block, 0 while on the static block
    emitter.instruction("cbnz x8, __rt_sfor_grow");                             // already heap-backed: realloc in place
    emitter.instruction("mov x0, x10");                                         // malloc(extra capacity)
    emitter.bl_c("malloc");
    emitter.instruction("str x0, [sp, #32]");                                   // keep the fresh block (never over the saved LR)
    emitter.instruction("ldr x2, [sp, #16]");                                   // bytes already written
    emitter.instruction("cbz x2, __rt_sfor_store");                             // nothing to migrate
    emitter.instruction("mov x1, x0");                                          // memcpy source slot: the fresh block
    abi::emit_symbol_address(emitter, "x0", "_stream_filter_buf");
    emitter.instruction("mov x9, x1");                                          // keep the destination
    emitter.instruction("mov x1, x0");                                          // memcpy source = the static block
    emitter.instruction("mov x0, x9");                                          // memcpy destination = the fresh block
    emitter.bl_c("memcpy");
    emitter.instruction("ldr x0, [sp, #32]");                                   // the fresh block
    emitter.instruction("b __rt_sfor_store");                                   // branch to __rt_sfor_store

    emitter.label("__rt_sfor_grow");
    emitter.instruction("mov x0, x8");                                          // the current heap block
    emitter.instruction("mov x1, x10");                                         // grow to the chosen capacity
    emitter.bl_c("realloc");

    emitter.label("__rt_sfor_store");
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the capacity the allocator call clobbered
    abi::emit_symbol_address(emitter, "x9", "_stream_filter_out_ptr");
    emitter.instruction("str x0, [x9]");                                        // publish the block
    abi::emit_symbol_address(emitter, "x9", "_stream_filter_out_cap");
    emitter.instruction("str x10, [x9]");                                       // publish its capacity
    emitter.instruction("ldp x29, x30, [sp], #48");                             // restore linkage
    emitter.instruction("b __rt_sfor_done");                                    // branch to __rt_sfor_done

    emitter.label("__rt_sfor_ready");
    abi::emit_symbol_address(emitter, "x9", "_stream_filter_out_ptr");
    emitter.instruction("ldr x0, [x9]");                                        // heap block, or 0 before the first growth
    emitter.instruction("cbnz x0, __rt_sfor_done");                             // a heap block is the base
    abi::emit_symbol_address(emitter, "x0", "_stream_filter_buf");              // otherwise the static fast path
    emitter.label("__rt_sfor_done");
    emitter.instruction("ret");                                                 // return to the caller
}

/// AArch64 `__rt_stream_filter_out_release`, called once at shutdown.
fn emit_release_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: release the user-filter output staging buffer ---");
    emitter.label_global("__rt_stream_filter_out_release");
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save linkage for the libc call
    emitter.instruction("add x29, sp, #0");                                     // compute the address or sum
    abi::emit_symbol_address(emitter, "x9", "_stream_filter_out_ptr");
    emitter.instruction("ldr x0, [x9]");                                        // the grown block, if any
    emitter.instruction("str xzr, [x9]");                                       // unpublish before the free
    abi::emit_symbol_address(emitter, "x9", "_stream_filter_out_cap");
    emitter.instruction("str xzr, [x9]");                                       // forget the capacity with the block
    emitter.instruction("cbz x0, __rt_sfor_release_done");                      // no growth happened
    emitter.bl_c("free");
    emitter.label("__rt_sfor_release_done");
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore linkage
    emitter.instruction("ret");                                                 // return to the caller
}

/// x86_64 `__rt_stream_filter_out_reserve`.
fn emit_reserve_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: grow the user-filter output staging buffer ---");
    emitter.label_global("__rt_stream_filter_out_reserve");

    abi::emit_symbol_address(emitter, "r9", "_stream_filter_out_cap");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // current owned capacity
    emitter.instruction("cmp rax, r9");                                         // does the request fit?
    emitter.instruction("jbe __rt_sfor_ready_x");                               // the static block or the current heap block is enough

    emitter.instruction("mov r10, r9");                                         // move the value
    emitter.instruction("shl r10, 1");                                          // double the current capacity
    abi::emit_load_int_immediate(emitter, "r11", FILTER_OUT_MIN_CAPACITY);
    emitter.instruction("cmp r10, r11");                                        // is the doubling below the floor?
    emitter.instruction("cmovb r10, r11");                                      // start at the floor
    emitter.instruction("cmp r10, rax");                                        // does the request exceed it?
    emitter.instruction("cmovb r10, rax");                                      // honour the request verbatim

    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // move the value
    emitter.instruction("sub rsp, 32");                                         // aligned spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // bytes already written
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // chosen capacity across the allocator call
    abi::emit_symbol_address(emitter, "r11", "_stream_filter_out_ptr");
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // current heap block, 0 while on the static block
    emitter.instruction("test r11, r11");                                       // test the flag or mask
    emitter.instruction("jnz __rt_sfor_grow_x");                                // already heap-backed: realloc in place
    emitter.instruction("mov rdi, r10");                                        // malloc(extra capacity)
    emitter.bl_c("malloc");
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the fresh block
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // bytes already written
    emitter.instruction("test rdx, rdx");                                       // test the flag or mask
    emitter.instruction("jz __rt_sfor_store_x");                                // nothing to migrate
    emitter.instruction("mov rdi, rax");                                        // memcpy destination = the fresh block
    abi::emit_symbol_address(emitter, "rsi", "_stream_filter_buf");
    emitter.bl_c("memcpy");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // the fresh block
    emitter.instruction("jmp __rt_sfor_store_x");                               // branch to __rt_sfor_store_x

    emitter.label("__rt_sfor_grow_x");
    emitter.instruction("mov rdi, r11");                                        // the current heap block
    emitter.instruction("mov rsi, r10");                                        // grow to the chosen capacity
    emitter.bl_c("realloc");

    emitter.label("__rt_sfor_store_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the capacity the allocator call clobbered
    abi::emit_symbol_address(emitter, "r9", "_stream_filter_out_ptr");
    emitter.instruction("mov QWORD PTR [r9], rax");                             // publish the block
    abi::emit_symbol_address(emitter, "r9", "_stream_filter_out_cap");
    emitter.instruction("mov QWORD PTR [r9], r10");                             // publish its capacity
    emitter.instruction("add rsp, 32");                                         // release the spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_sfor_done_x");                                // branch to __rt_sfor_done_x

    emitter.label("__rt_sfor_ready_x");
    abi::emit_symbol_address(emitter, "r9", "_stream_filter_out_ptr");
    emitter.instruction("mov rax, QWORD PTR [r9]");                             // heap block, or 0 before the first growth
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jnz __rt_sfor_done_x");                                // a heap block is the base
    abi::emit_symbol_address(emitter, "rax", "_stream_filter_buf");             // otherwise the static fast path
    emitter.label("__rt_sfor_done_x");
    emitter.instruction("ret");                                                 // return to the caller
}

/// x86_64 `__rt_stream_filter_out_release`, called once at shutdown.
fn emit_release_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: release the user-filter output staging buffer ---");
    emitter.label_global("__rt_stream_filter_out_release");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // move the value
    abi::emit_symbol_address(emitter, "r9", "_stream_filter_out_ptr");
    emitter.instruction("mov rdi, QWORD PTR [r9]");                             // the grown block, if any
    emitter.instruction("mov QWORD PTR [r9], 0");                               // unpublish before the free
    abi::emit_symbol_address(emitter, "r9", "_stream_filter_out_cap");
    emitter.instruction("mov QWORD PTR [r9], 0");                               // forget the capacity with the block
    emitter.instruction("test rdi, rdi");                                       // test the flag or mask
    emitter.instruction("jz __rt_sfor_release_done_x");                         // no growth happened
    emitter.bl_c("free");
    emitter.label("__rt_sfor_release_done_x");
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller
}
