//! Purpose:
//! Emits the per-descriptor stream filter chain runtime: the extra-filter node
//! pool, append/prepend insertion, fd teardown, and whole-chain application.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - `__rt_fread`, `__rt_fwrite`, `fclose`, `stream_filter_remove`, and the
//!   `php://filter` literal-open stamps.
//!
//! Key details:
//! - `_stream_read_filters` / `_stream_write_filters` are growable `fd_tables`
//!   descriptors holding the first filter id per descriptor. Further filters live
//!   in the fixed `_stream_filter_chain_nodes` pool (u16 next index + u16 id, index 0
//!   is null), with one u16 head per descriptor in the growable
//!   `_stream_read_filter_extra_heads` / `_stream_write_filter_extra_heads` descriptors.
//! - Node ids are zero when free, so allocation is a bounded linear scan and
//!   teardown only has to clear the ids of the nodes it reaches.
//! - `__rt_stream_filter_chain_apply` applies in-place built-in filters and
//!   user filters. Compressor/transcoder write filters (ids 4/10/12 on the
//!   write chain) terminate the chain; filters after them stay unapplied.

use crate::codegen_support::fd_tables::{self, FdTable};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Maximum number of extra chain nodes a program can hold at once.
///
/// The first filter of every descriptor needs no node, so this bounds the
/// total number of additional filters across every live stream. A linear scan
/// finds a free node; a full pool drops the new filter instead of corrupting
/// adjacent runtime state.
pub(crate) const FILTER_CHAIN_NODES: usize = 4096;

/// Bytes per chain node: `u16 next` followed by `u16 id`.
pub(crate) const FILTER_CHAIN_NODE_BYTES: usize = 4;

/// Emits the chain insertion helper for the current target.
pub(crate) fn emit_stream_filter_chain_add(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_chain_add_x86_64(emitter);
        return;
    }
    emit_chain_add_aarch64(emitter);
}

/// Emits the chain teardown helper for the current target.
pub(crate) fn emit_stream_filter_chain_close(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_chain_close_x86_64(emitter);
        return;
    }
    emit_chain_close_aarch64(emitter);
}

/// Emits the whole-chain application helper for the current target.
pub(crate) fn emit_stream_filter_chain_apply(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_chain_apply_x86_64(emitter);
        return;
    }
    emit_chain_apply_aarch64(emitter);
}

/// ARM64 chain insertion: `x0 = fd`, `x1 = direction`, `x2 = id`, `x3 = prepend`.
fn emit_chain_add_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_filter_chain_add ---");
    emitter.label_global("__rt_stream_filter_chain_add");
    emitter.instruction("sub sp, sp, #80");                                     // frame for the descriptor, arguments, and the four fd-table entry addresses
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the descriptor
    emitter.instruction("str x1, [sp, #8]");                                    // save the direction selector
    emitter.instruction("str x2, [sp, #16]");                                   // save the filter id
    emitter.instruction("str x3, [sp, #24]");                                   // save the prepend flag
    abi::emit_load_int_immediate(emitter, "x9", fd_tables::MAX_FD);
    emitter.instruction("cmp x0, x9");                                          // negative or synthetic descriptor (unsigned compare)?
    emitter.instruction("b.hs __rt_sfca_done");                                 // such descriptors keep no chain state
    emitter.instruction("cbnz x1, __rt_sfca_write_tables");                     // direction 1 selects the write tables
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the read table growth
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadFilters, "x0", "x9");
    emitter.instruction("str x9, [sp, #32]");                                   // save the writable read first-filter entry
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the extra-head growth
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadFilterExtraHeads, "x0", "x9");
    emitter.instruction("str x9, [sp, #40]");                                   // save the writable read extra-chain head entry
    emitter.instruction("b __rt_sfca_tables_ready");                            // continue with the selected read tables
    emitter.label("__rt_sfca_write_tables");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the write table growth
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::WriteFilters, "x0", "x9");
    emitter.instruction("str x9, [sp, #32]");                                   // save the writable write first-filter entry
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the extra-head growth
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::WriteFilterExtraHeads, "x0", "x9");
    emitter.instruction("str x9, [sp, #40]");                                   // save the writable write extra-chain head entry
    emitter.label("__rt_sfca_tables_ready");
    emitter.instruction("ldr x9, [sp, #32]");                                   // load the read-only first-filter entry
    emitter.instruction("ldrb w11, [x9]");                                      // load the current first filter id
    emitter.instruction("cbnz w11, __rt_sfca_have_first");                      // an existing filter needs an extra node
    emitter.instruction("ldr x9, [sp, #32]");                                   // load the writable first-filter entry
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the new filter id
    emitter.instruction("strb w2, [x9]");                                       // publish the first filter directly
    emitter.instruction("b __rt_sfca_done");                                    // the chain now has one filter
    emitter.label("__rt_sfca_have_first");
    emitter.instruction("mov x12, #1");                                         // node index 1 is the first reusable slot
    emitter.label("__rt_sfca_alloc");
    emitter.instruction("cmp x12, #4096");                                      // exhausted the chain-node pool?
    emitter.instruction("b.gt __rt_sfca_done");                                 // drop the filter when no node is free
    abi::emit_symbol_address(emitter, "x13", "_stream_filter_chain_nodes");
    emitter.instruction("add x13, x13, x12, lsl #2");                           // select the candidate node record
    emitter.instruction("ldrh w14, [x13, #2]");                                 // load the node filter id (0 = free)
    emitter.instruction("cbz w14, __rt_sfca_allocated");                        // a zero id marks a reusable node
    emitter.instruction("add x12, x12, #1");                                    // advance to the next candidate node
    emitter.instruction("b __rt_sfca_alloc");                                   // continue scanning the pool
    emitter.label("__rt_sfca_allocated");
    emitter.instruction("ldr x3, [sp, #24]");                                   // reload the prepend flag
    emitter.instruction("cbz x3, __rt_sfca_append");                            // append when the flag is clear
    emitter.instruction("ldr x9, [sp, #32]");                                   // load the read-only first-filter entry
    emitter.instruction("ldrb w11, [x9]");                                      // load the displaced first filter id
    emitter.instruction("strh w11, [x13, #2]");                                 // store the displaced id in the new node
    emitter.instruction("ldr x10, [sp, #40]");                                  // load the extra-head entry
    emitter.instruction("ldrh w14, [x10]");                                     // load the current extra-chain head
    emitter.instruction("strh w14, [x13]");                                     // link the displaced head after the new node
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the new filter id
    emitter.instruction("ldr x9, [sp, #32]");                                   // load the writable first-filter entry
    emitter.instruction("strb w2, [x9]");                                       // publish the new first filter id
    emitter.instruction("ldr x10, [sp, #40]");                                  // load the extra-head entry
    emitter.instruction("strh w12, [x10]");                                     // publish the new extra-chain head
    emitter.instruction("b __rt_sfca_done");                                    // prepend complete
    emitter.label("__rt_sfca_append");
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the new filter id
    emitter.instruction("strh w2, [x13, #2]");                                  // store the new id in the allocated node
    emitter.instruction("strh wzr, [x13]");                                     // the appended node terminates the chain
    emitter.instruction("ldr x10, [sp, #40]");                                  // load the extra-head entry
    emitter.instruction("ldrh w14, [x10]");                                     // load the current extra-chain head
    emitter.instruction("cbnz w14, __rt_sfca_walk");                            // walk an existing tail when present
    emitter.instruction("ldr x10, [sp, #40]");                                  // load the extra-head entry
    emitter.instruction("strh w12, [x10]");                                     // publish the first extra node
    emitter.instruction("b __rt_sfca_done");                                    // append complete
    emitter.label("__rt_sfca_walk");
    abi::emit_symbol_address(emitter, "x13", "_stream_filter_chain_nodes");
    emitter.instruction("add x13, x13, x14, lsl #2");                           // select the current tail node
    emitter.instruction("ldrh w15, [x13]");                                     // load the tail next index
    emitter.instruction("cbz w15, __rt_sfca_walk_tail");                        // the final node receives the new link
    emitter.instruction("mov x14, x15");                                        // advance to the next node
    emitter.instruction("b __rt_sfca_walk");                                    // continue walking the chain
    emitter.label("__rt_sfca_walk_tail");
    emitter.instruction("strh w12, [x13]");                                     // link the new node after the tail
    emitter.label("__rt_sfca_done");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the chain caller
}

/// x86_64 chain insertion: `rdi = fd`, `rsi = direction`, `rdx = id`, `rcx = prepend`.
fn emit_chain_add_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_filter_chain_add ---");
    emitter.label_global("__rt_stream_filter_chain_add");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 80");                                         // frame for the descriptor, arguments, and the four fd-table entry addresses
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the descriptor
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the direction selector
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the filter id
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save the prepend flag
    emitter.instruction(&format!("cmp rdi, {}", fd_tables::MAX_FD));           // negative or synthetic descriptor (unsigned compare)?
    emitter.instruction("jae __rt_sfca_done_x86");                              // such descriptors keep no chain state
    emitter.instruction("test rsi, rsi");                                       // direction 0 selects the read tables
    emitter.instruction("jnz __rt_sfca_write_tables_x86");                      // direction 1 selects the write tables
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the read table growth
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadFilters, "rdi", "r9");
    emitter.instruction("mov QWORD PTR [rbp - 40], r9");                        // save the writable read first-filter entry
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the extra-head growth
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadFilterExtraHeads, "rdi", "r9");
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // save the writable read extra-chain head entry
    emitter.instruction("jmp __rt_sfca_tables_ready_x86");                      // continue with the selected read tables
    emitter.label("__rt_sfca_write_tables_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the write table growth
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::WriteFilters, "rdi", "r9");
    emitter.instruction("mov QWORD PTR [rbp - 40], r9");                        // save the writable write first-filter entry
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the extra-head growth
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::WriteFilterExtraHeads, "rdi", "r9");
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // save the writable write extra-chain head entry
    emitter.label("__rt_sfca_tables_ready_x86");
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // load the read-only first-filter entry
    emitter.instruction("movzx eax, BYTE PTR [r9]");                            // load the current first filter id
    emitter.instruction("test eax, eax");                                       // does a first filter already exist?
    emitter.instruction("jnz __rt_sfca_have_first_x86");                        // an existing filter needs an extra node
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // load the writable first-filter entry
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the new filter id
    emitter.instruction("mov BYTE PTR [r9], dl");                               // publish the first filter directly
    emitter.instruction("jmp __rt_sfca_done_x86");                              // the chain now has one filter
    emitter.label("__rt_sfca_have_first_x86");
    emitter.instruction("mov r11d, 1");                                         // node index 1 is the first reusable slot
    emitter.label("__rt_sfca_alloc_x86");
    emitter.instruction("cmp r11d, 4096");                                      // exhausted the chain-node pool?
    emitter.instruction("ja __rt_sfca_done_x86");                               // drop the filter when no node is free
    abi::emit_symbol_address(emitter, "r12", "_stream_filter_chain_nodes");
    emitter.instruction("lea r12, [r12 + r11 * 4]");                            // select the candidate node record
    emitter.instruction("movzx eax, WORD PTR [r12 + 2]");                       // load the node filter id (0 = free)
    emitter.instruction("test eax, eax");                                       // is this node reusable?
    emitter.instruction("jz __rt_sfca_allocated_x86");                          // a zero id marks a reusable node
    emitter.instruction("inc r11d");                                            // advance to the next candidate node
    emitter.instruction("jmp __rt_sfca_alloc_x86");                             // continue scanning the pool
    emitter.label("__rt_sfca_allocated_x86");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the prepend flag
    emitter.instruction("test rcx, rcx");                                       // does this insert at the head?
    emitter.instruction("jz __rt_sfca_append_x86");                             // append when the flag is clear
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // load the read-only first-filter entry
    emitter.instruction("movzx eax, BYTE PTR [r9]");                            // load the displaced first filter id
    emitter.instruction("mov WORD PTR [r12 + 2], ax");                          // store the displaced id in the new node
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // load the extra-head entry
    emitter.instruction("movzx eax, WORD PTR [r10]");                           // load the current extra-chain head
    emitter.instruction("mov WORD PTR [r12], ax");                              // link the displaced head after the new node
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the new filter id
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // load the writable first-filter entry
    emitter.instruction("mov BYTE PTR [r9], dl");                               // publish the new first filter id
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // load the extra-head entry
    emitter.instruction("mov WORD PTR [r10], r11w");                            // publish the new extra-chain head
    emitter.instruction("jmp __rt_sfca_done_x86");                              // prepend complete
    emitter.label("__rt_sfca_append_x86");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the new filter id
    emitter.instruction("mov WORD PTR [r12 + 2], dx");                          // store the new id in the allocated node
    emitter.instruction("mov WORD PTR [r12], 0");                               // the appended node terminates the chain
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // load the extra-head entry
    emitter.instruction("movzx eax, WORD PTR [r10]");                           // load the current extra-chain head
    emitter.instruction("test eax, eax");                                       // does an extra node already exist?
    emitter.instruction("jnz __rt_sfca_walk_x86");                              // walk an existing tail when present
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // load the extra-head entry
    emitter.instruction("mov WORD PTR [r10], r11w");                            // publish the first extra node
    emitter.instruction("jmp __rt_sfca_done_x86");                              // append complete
    emitter.label("__rt_sfca_walk_x86");
    abi::emit_symbol_address(emitter, "r12", "_stream_filter_chain_nodes");
    emitter.instruction("lea r12, [r12 + rax * 4]");                            // select the current tail node
    emitter.instruction("movzx ecx, WORD PTR [r12]");                           // load the tail next index
    emitter.instruction("test ecx, ecx");                                       // is this the final node?
    emitter.instruction("jz __rt_sfca_walk_tail_x86");                          // the final node receives the new link
    emitter.instruction("mov eax, ecx");                                        // advance to the next node
    emitter.instruction("jmp __rt_sfca_walk_x86");                              // continue walking the chain
    emitter.label("__rt_sfca_walk_tail_x86");
    emitter.instruction("mov WORD PTR [r12], r11w");                            // link the new node after the tail
    emitter.label("__rt_sfca_done_x86");
    emitter.instruction("leave");                                               // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the chain caller
}

/// ARM64 chain teardown: `x0 = fd`.
fn emit_chain_close_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_filter_chain_close ---");
    emitter.label_global("__rt_stream_filter_chain_close");
    abi::emit_load_int_immediate(emitter, "x9", fd_tables::MAX_FD);
    emitter.instruction("cmp x0, x9");                                          // negative or synthetic descriptor (unsigned compare)?
    emitter.instruction("b.hs __rt_sfcc_ret");                                  // such descriptors keep no chain state
    emitter.instruction("sub sp, sp, #48");                                     // frame for the descriptor and table entries
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the descriptor
    emitter.instruction("str xzr, [sp, #8]");                                   // start with the read direction
    emitter.label("__rt_sfcc_dir_loop");
    emitter.instruction("ldr x1, [sp, #8]");                                    // load the current direction selector
    emitter.instruction("cbnz x1, __rt_sfcc_write_tables");                     // direction 1 selects the write tables
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the read table lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadFilters, "x0", "x9", "x10");
    emitter.instruction("str x9, [sp, #16]");                                   // save the read first-filter entry
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the extra-head lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadFilterExtraHeads, "x0", "x9", "x10");
    emitter.instruction("str x9, [sp, #24]");                                   // save the read extra-chain head entry
    emitter.instruction("b __rt_sfcc_tables_ready");                            // continue with the read tables
    emitter.label("__rt_sfcc_write_tables");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the write table lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilters, "x0", "x9", "x10");
    emitter.instruction("str x9, [sp, #16]");                                   // save the write first-filter entry
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the extra-head lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilterExtraHeads, "x0", "x9", "x10");
    emitter.instruction("str x9, [sp, #24]");                                   // save the write extra-chain head entry
    emitter.label("__rt_sfcc_tables_ready");
    emitter.instruction("ldr x9, [sp, #16]");                                   // load the first-filter entry
    emitter.instruction("strb wzr, [x9]");                                      // clear the first filter slot
    emitter.instruction("ldr x10, [sp, #24]");                                  // load the extra-head entry
    emitter.instruction("ldrh w11, [x10]");                                     // load the extra-chain head
    emitter.instruction("strh wzr, [x10]");                                     // detach the extra chain from this descriptor
    emitter.label("__rt_sfcc_free_loop");
    emitter.instruction("cbz w11, __rt_sfcc_dir_done");                         // stop after the final extra node
    abi::emit_symbol_address(emitter, "x12", "_stream_filter_chain_nodes");
    emitter.instruction("add x12, x12, x11, lsl #2");                           // select the node to release
    emitter.instruction("ldrh w13, [x12]");                                     // load the node next index
    emitter.instruction("strh wzr, [x12]");                                     // clear the released node next link
    emitter.instruction("strh wzr, [x12, #2]");                                 // mark the node free with id 0
    emitter.instruction("mov w11, w13");                                        // advance to the next node
    emitter.instruction("b __rt_sfcc_free_loop");                               // continue releasing the chain
    emitter.label("__rt_sfcc_dir_done");
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload the current direction selector
    emitter.instruction("add x1, x1, #1");                                      // select the next direction
    emitter.instruction("str x1, [sp, #8]");                                    // save the advanced direction
    emitter.instruction("cmp x1, #2");                                          // processed both directions?
    emitter.instruction("b.lt __rt_sfcc_dir_loop");                             // release the write chain next
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.label("__rt_sfcc_ret");
    emitter.instruction("ret");                                                 // return to the close caller
}

/// x86_64 chain teardown: `rdi = fd`.
fn emit_chain_close_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_filter_chain_close ---");
    emitter.label_global("__rt_stream_filter_chain_close");
    emitter.instruction(&format!("cmp rdi, {}", fd_tables::MAX_FD));           // negative or synthetic descriptor (unsigned compare)?
    emitter.instruction("jae __rt_sfcc_ret_x86");                               // such descriptors keep no chain state
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 48");                                         // frame for the descriptor and table entries
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the descriptor
    emitter.instruction("mov QWORD PTR [rbp - 16], 0");                         // start with the read direction
    emitter.label("__rt_sfcc_dir_loop_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // load the current direction selector
    emitter.instruction("test rax, rax");                                       // direction 0 selects the read tables
    emitter.instruction("jnz __rt_sfcc_write_tables_x86");                      // direction 1 selects the write tables
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the read table lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadFilters, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [rbp - 24], r9");                        // save the read first-filter entry
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the extra-head lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadFilterExtraHeads, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // save the read extra-chain head entry
    emitter.instruction("jmp __rt_sfcc_tables_ready_x86");                      // continue with the read tables
    emitter.label("__rt_sfcc_write_tables_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the write table lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilters, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [rbp - 24], r9");                        // save the write first-filter entry
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the extra-head lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilterExtraHeads, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // save the write extra-chain head entry
    emitter.label("__rt_sfcc_tables_ready_x86");
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // load the first-filter entry
    emitter.instruction("mov BYTE PTR [r9], 0");                                // clear the first filter slot
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // load the extra-head entry
    emitter.instruction("movzx eax, WORD PTR [r10]");                           // load the extra-chain head
    emitter.instruction("mov WORD PTR [r10], 0");                               // detach the extra chain from this descriptor
    emitter.label("__rt_sfcc_free_loop_x86");
    emitter.instruction("test eax, eax");                                       // reached the end of the extra chain?
    emitter.instruction("jz __rt_sfcc_dir_done_x86");                           // stop after the final extra node
    abi::emit_symbol_address(emitter, "r12", "_stream_filter_chain_nodes");
    emitter.instruction("lea r12, [r12 + rax * 4]");                            // select the node to release
    emitter.instruction("movzx ecx, WORD PTR [r12]");                           // load the node next index
    emitter.instruction("mov WORD PTR [r12], 0");                               // clear the released node next link
    emitter.instruction("mov WORD PTR [r12 + 2], 0");                           // mark the node free with id 0
    emitter.instruction("mov eax, ecx");                                        // advance to the next node
    emitter.instruction("jmp __rt_sfcc_free_loop_x86");                         // continue releasing the chain
    emitter.label("__rt_sfcc_dir_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the current direction selector
    emitter.instruction("inc rax");                                             // select the next direction
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the advanced direction
    emitter.instruction("cmp rax, 2");                                          // processed both directions?
    emitter.instruction("jl __rt_sfcc_dir_loop_x86");                           // release the write chain next
    emitter.instruction("leave");                                               // restore the caller frame pointer
    emitter.label("__rt_sfcc_ret_x86");
    emitter.instruction("ret");                                                 // return to the close caller
}

/// ARM64 whole-chain application: `x0 = fd`, `x1 = ptr`, `x2 = len`, `x3 = direction`.
fn emit_chain_apply_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_filter_chain_apply ---");
    emitter.label_global("__rt_stream_filter_chain_apply");
    emitter.instruction("sub sp, sp, #96");                                     // frame for the descriptor, direction, buffer, and chain cursor
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the descriptor
    emitter.instruction("str x3, [sp, #8]");                                    // save the direction selector
    emitter.instruction("str x1, [sp, #16]");                                   // save the buffer pointer
    emitter.instruction("str x2, [sp, #24]");                                   // save the buffer length
    abi::emit_load_int_immediate(emitter, "x9", fd_tables::MAX_FD);
    emitter.instruction("cmp x0, x9");                                          // negative or synthetic descriptor (unsigned compare)?
    emitter.instruction("b.hs __rt_sfcap_done");                                // such descriptors keep no chain state
    emitter.instruction("cbnz x3, __rt_sfcap_write_tables");                    // direction 1 selects the write tables
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the read table lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadFilters, "x0", "x9", "x10");
    emitter.instruction("str x9, [sp, #56]");                                   // save the read first-filter entry
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the extra-head lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadFilterExtraHeads, "x0", "x9", "x10");
    emitter.instruction("str x9, [sp, #64]");                                   // save the read extra-chain head entry
    emitter.instruction("b __rt_sfcap_tables_ready");                           // continue with the read tables
    emitter.label("__rt_sfcap_write_tables");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the write table lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilters, "x0", "x9", "x10");
    emitter.instruction("str x9, [sp, #56]");                                   // save the write first-filter entry
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor for the extra-head lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilterExtraHeads, "x0", "x9", "x10");
    emitter.instruction("str x9, [sp, #64]");                                   // save the write extra-chain head entry
    emitter.label("__rt_sfcap_tables_ready");
    emitter.instruction("ldr x9, [sp, #56]");                                   // load the first-filter entry
    emitter.instruction("ldrb w4, [x9]");                                       // load the first filter id
    emitter.instruction("str x4, [sp, #32]");                                   // save the current filter id
    emitter.instruction("mov x5, #1");                                          // mark the first-filter phase
    emitter.instruction("str x5, [sp, #40]");                                   // save the first-filter phase flag
    emitter.instruction("ldr x10, [sp, #64]");                                  // load the extra-head entry
    emitter.instruction("ldrh w6, [x10]");                                      // load the extra-chain head
    emitter.instruction("str x6, [sp, #48]");                                   // save the extra-chain head
    emitter.label("__rt_sfcap_loop");
    emitter.instruction("ldr x4, [sp, #32]");                                   // reload the current filter id
    emitter.instruction("cbnz x4, __rt_sfcap_apply");                           // apply the filter when the id is non-zero
    emitter.instruction("ldr x6, [sp, #48]");                                   // reload the next extra node index
    emitter.instruction("cbz x6, __rt_sfcap_done");                             // stop after the final extra node
    abi::emit_symbol_address(emitter, "x12", "_stream_filter_chain_nodes");
    emitter.instruction("add x12, x12, x6, lsl #2");                            // select the next extra node
    emitter.instruction("ldrh w13, [x12]");                                     // load the node next index
    emitter.instruction("str x13, [sp, #48]");                                  // save the following node index
    emitter.instruction("ldrh w4, [x12, #2]");                                  // load the node filter id
    emitter.instruction("str x4, [sp, #32]");                                   // save the current filter id
    emitter.instruction("b __rt_sfcap_loop");                                   // apply the loaded filter id
    emitter.label("__rt_sfcap_apply");
    emitter.instruction("cmp x4, #128");                                        // user-filter id range (>= USER_FILTER_ID_BASE)?
    emitter.instruction("b.ge __rt_sfcap_user");                                // dispatch user filters through the callable adapter
    emitter.instruction("ldr x3, [sp, #8]");                                    // reload the direction selector
    emitter.instruction("cbz x3, __rt_sfcap_builtin");                          // read filters apply every built-in id
    emitter.instruction("cmp x4, #4");                                          // is this the zlib.deflate write filter?
    emitter.instruction("b.eq __rt_sfcap_done");                                // compressor filters terminate the chain
    emitter.instruction("cmp x4, #10");                                         // is this the bzip2.compress write filter?
    emitter.instruction("b.eq __rt_sfcap_done");                                // compressor filters terminate the chain
    emitter.instruction("cmp x4, #12");                                         // is this the convert.iconv write filter?
    emitter.instruction("b.eq __rt_sfcap_done");                                // transcoder filters terminate the chain
    emitter.label("__rt_sfcap_builtin");
    emitter.instruction("ldr x1, [sp, #16]");                                   // reload the buffer pointer
    emitter.instruction("ldr x2, [sp, #24]");                                   // reload the buffer length
    emitter.instruction("mov x3, x4");                                          // pass the current built-in filter id
    emitter.instruction("bl __rt_apply_stream_filter");                         // transform the buffer in place; x2 may shrink
    emitter.instruction("str x1, [sp, #16]");                                   // save the transformed buffer pointer
    emitter.instruction("str x2, [sp, #24]");                                   // save the transformed buffer length
    emitter.instruction("b __rt_sfcap_next");                                   // advance the chain cursor
    emitter.label("__rt_sfcap_user");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the descriptor
    emitter.instruction("ldr x1, [sp, #16]");                                   // reload the buffer pointer
    emitter.instruction("ldr x2, [sp, #24]");                                   // reload the buffer length
    emitter.instruction("ldr x3, [sp, #8]");                                    // reload the direction selector
    emitter.instruction("bl __rt_apply_user_stream_filter");                    // x1/x2 <- user filter's transformed string
    emitter.instruction("str x1, [sp, #16]");                                   // save the user-filter buffer pointer
    emitter.instruction("str x2, [sp, #24]");                                   // save the user-filter buffer length
    emitter.label("__rt_sfcap_next");
    emitter.instruction("ldr x5, [sp, #40]");                                   // reload the first-filter phase flag
    emitter.instruction("cbz x5, __rt_sfcap_clear_current");                    // already past the first filter
    emitter.instruction("str xzr, [sp, #40]");                                  // leave the first-filter phase
    emitter.label("__rt_sfcap_clear_current");
    emitter.instruction("str xzr, [sp, #32]");                                  // move the cursor to the extra chain
    emitter.instruction("b __rt_sfcap_loop");                                   // continue with the next chain entry
    emitter.label("__rt_sfcap_done");
    emitter.instruction("ldr x1, [sp, #16]");                                   // return the transformed buffer pointer
    emitter.instruction("ldr x2, [sp, #24]");                                   // return the transformed buffer length
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the fread/fwrite caller
}

/// x86_64 whole-chain application: `rdi = fd`, `rsi = ptr`, `rdx = len`, `rcx = direction`.
fn emit_chain_apply_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_filter_chain_apply ---");
    emitter.label_global("__rt_stream_filter_chain_apply");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 80");                                         // frame for the descriptor, direction, buffer, and chain cursor
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the descriptor
    emitter.instruction("mov QWORD PTR [rbp - 16], rcx");                       // save the direction selector
    emitter.instruction("mov QWORD PTR [rbp - 24], rsi");                       // save the buffer pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // save the buffer length
    emitter.instruction(&format!("cmp rdi, {}", fd_tables::MAX_FD));           // negative or synthetic descriptor (unsigned compare)?
    emitter.instruction("jae __rt_sfcap_done_x86");                             // such descriptors keep no chain state
    emitter.instruction("test rcx, rcx");                                       // direction 0 selects the read tables
    emitter.instruction("jnz __rt_sfcap_write_tables_x86");                     // direction 1 selects the write tables
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the read table lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadFilters, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [rbp - 64], r9");                        // save the read first-filter entry
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the extra-head lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadFilterExtraHeads, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [rbp - 72], r9");                        // save the read extra-chain head entry
    emitter.instruction("jmp __rt_sfcap_tables_ready_x86");                     // continue with the read tables
    emitter.label("__rt_sfcap_write_tables_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the write table lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilters, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [rbp - 64], r9");                        // save the write first-filter entry
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the extra-head lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::WriteFilterExtraHeads, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [rbp - 72], r9");                        // save the write extra-chain head entry
    emitter.label("__rt_sfcap_tables_ready_x86");
    emitter.instruction("mov r9, QWORD PTR [rbp - 64]");                        // load the first-filter entry
    emitter.instruction("movzx eax, BYTE PTR [r9]");                            // load the first filter id
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the current filter id
    emitter.instruction("mov QWORD PTR [rbp - 48], 1");                         // mark the first-filter phase
    emitter.instruction("mov r10, QWORD PTR [rbp - 72]");                       // load the extra-head entry
    emitter.instruction("movzx eax, WORD PTR [r10]");                           // load the extra-chain head
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the extra-chain head
    emitter.label("__rt_sfcap_loop_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the current filter id
    emitter.instruction("test rax, rax");                                       // is a filter id ready?
    emitter.instruction("jnz __rt_sfcap_apply_x86");                            // apply the filter when the id is non-zero
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // reload the next extra node index
    emitter.instruction("test rcx, rcx");                                       // reached the end of the extra chain?
    emitter.instruction("jz __rt_sfcap_done_x86");                              // stop after the final extra node
    abi::emit_symbol_address(emitter, "r12", "_stream_filter_chain_nodes");
    emitter.instruction("lea r12, [r12 + rcx * 4]");                            // select the next extra node
    emitter.instruction("movzx eax, WORD PTR [r12]");                           // load the node next index
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the following node index
    emitter.instruction("movzx eax, WORD PTR [r12 + 2]");                       // load the node filter id
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the current filter id
    emitter.instruction("jmp __rt_sfcap_loop_x86");                             // apply the loaded filter id
    emitter.label("__rt_sfcap_apply_x86");
    emitter.instruction("cmp rax, 128");                                        // user-filter id range (>= USER_FILTER_ID_BASE)?
    emitter.instruction("jge __rt_sfcap_user_x86");                             // dispatch user filters through the callable adapter
    emitter.instruction("cmp QWORD PTR [rbp - 16], 0");                         // is this the read direction?
    emitter.instruction("je __rt_sfcap_builtin_x86");                           // read filters apply every built-in id
    emitter.instruction("cmp rax, 4");                                          // is this the zlib.deflate write filter?
    emitter.instruction("je __rt_sfcap_done_x86");                              // compressor filters terminate the chain
    emitter.instruction("cmp rax, 10");                                         // is this the bzip2.compress write filter?
    emitter.instruction("je __rt_sfcap_done_x86");                              // compressor filters terminate the chain
    emitter.instruction("cmp rax, 12");                                         // is this the convert.iconv write filter?
    emitter.instruction("je __rt_sfcap_done_x86");                              // transcoder filters terminate the chain
    emitter.label("__rt_sfcap_builtin_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // reload the buffer pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // reload the buffer length
    emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                       // reload the current filter id
    emitter.instruction("call __rt_apply_stream_filter");                       // transform the buffer in place; rdx may shrink
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the transformed buffer pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // save the transformed buffer length
    emitter.instruction("jmp __rt_sfcap_next_x86");                             // advance the chain cursor
    emitter.label("__rt_sfcap_user_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // reload the buffer pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // reload the buffer length
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // reload the direction selector
    emitter.instruction("call __rt_apply_user_stream_filter");                  // rax/rdx <- user filter's transformed string
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the user-filter buffer pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // save the user-filter buffer length
    emitter.label("__rt_sfcap_next_x86");
    emitter.instruction("cmp QWORD PTR [rbp - 48], 0");                         // is this still the first filter?
    emitter.instruction("je __rt_sfcap_clear_current_x86");                     // already past the first filter
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // leave the first-filter phase
    emitter.label("__rt_sfcap_clear_current_x86");
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // move the cursor to the extra chain
    emitter.instruction("jmp __rt_sfcap_loop_x86");                             // continue with the next chain entry
    emitter.label("__rt_sfcap_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the transformed buffer pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // return the transformed buffer length
    emitter.instruction("leave");                                               // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the fread/fwrite caller
}
