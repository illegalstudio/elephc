//! Purpose:
//! Emits per-call unserialize context lifecycle helpers for both supported architectures.
//!
//! Called from:
//! - `super::emit_unserialize()` between recursive decoding and object-storage helpers.
//!
//! Key details:
//! - Begin and end snapshot policy and depth; modern calls also snapshot the reference registry.
//! - A negative saved count marks legacy sharing, whose owners survive until the outer decode ends.
//! - A top-level begin releases the snapshots and allow-list a parse abandoned without unwinding
//!   left linked (an application worker keeps its heap across that request's end).

use crate::codegen_support::emit::Emitter;

/// Emits the AArch64 begin/end helpers that isolate one active unserialize call.
///
/// Nested calls snapshot the outer policy and parser depth into a linked heap
/// context. Modern hooks also copy populated reference slots; legacy hooks share them. The end helper preserves the parsed result,
/// releases the current call's owned allow-list, and restores the outer context.
pub(super) fn emit_unserialize_context_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize context begin/end ---");
    emitter.label_global("__rt_unserialize_begin");
    emitter.instruction("sub sp, sp, #32");                                     // reserve spills plus an ABI-aligned helper frame
    emitter.instruction("stp x29, x30, [sp, #16]");                             // preserve the caller frame and return address across allocation
    emitter.instruction("add x29, sp, #16");                                    // establish a stable frame for snapshot sizing
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_active");
    emitter.instruction("ldr x10, [x9]");                                       // load the active unserialize nesting count
    emitter.instruction("cbnz x10, __rt_unserialize_begin_nested");             // snapshot state only when a parser is already active
    emitter.instruction("mov x10, #1");                                         // mark the top-level parser active
    emitter.instruction("str x10, [x9]");                                       // publish the top-level nesting count
    // -- no outer parser exists, so any snapshot still linked, and any allow-list still
    //    published, is what a parse abandoned without unwinding left behind (an exit() in a
    //    hydration hook of an application worker's request): release them, oldest link last.
    //    Deferred hydration owners stay listed: their depth stamps are at least 1, so this
    //    call's end detaches and releases them with its own. --
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x0", "_unser_allowed_list", 0);
    emitter.instruction("cbz x0, __rt_unserialize_begin_drain");                // no stale allow-list was left published
    crate::codegen_support::abi::emit_store_zero_to_symbol(emitter, "_unser_allowed_list", 0);
    emitter.instruction("bl __rt_decref_array");                                // release the stale allow-list ownership
    emitter.label("__rt_unserialize_begin_drain");
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x0", "_unser_context", 0);
    emitter.instruction("cbz x0, __rt_unserialize_begin_reset");                // no stale snapshot is left: initialize the fresh state
    emitter.instruction("ldr x10, [x0]");                                       // load the stale snapshot's previous link
    crate::codegen_support::abi::emit_store_reg_to_symbol(emitter, "x10", "_unser_context", 0);
    emitter.instruction("str x0, [sp]");                                        // keep the unlinked snapshot across the list release
    emitter.instruction("ldr x0, [x0, #16]");                                   // load the allow-list the snapshot owns
    emitter.instruction("cbz x0, __rt_unserialize_begin_drain_free");           // the suspended call had no allow-list
    emitter.instruction("bl __rt_decref_array");                                // release the snapshot's allow-list ownership
    emitter.label("__rt_unserialize_begin_drain_free");
    emitter.instruction("ldr x0, [sp]");                                        // reload the unlinked stale snapshot
    emitter.instruction("bl __rt_heap_free");                                   // release the stale snapshot storage
    emitter.instruction("b __rt_unserialize_begin_drain");                      // continue with the next stale link

    emitter.label("__rt_unserialize_begin_nested");
    emitter.instruction("cmp x10, #256");                                       // has reentrant parser nesting reached its hard limit?
    emitter.instruction("b.lo __rt_unserialize_begin_nested_in_budget");        // keep the conditional branch inside the context helper atom
    emitter.instruction("b __rt_unser_depth_fatal");                            // reject another snapshot through the shared fatal path
    emitter.label("__rt_unserialize_begin_nested_in_budget");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_count");
    emitter.instruction("ldr x10, [x9]");                                       // load the outer registry's logical value count
    emitter.instruction("str x10, [sp]");                                       // preserve the logical count across context allocation
    emitter.instruction("mov x11, #65536");                                     // materialize the fixed registry capacity
    emitter.instruction("cmp x10, x11");                                        // does the logical count exceed the physical registry?
    emitter.instruction("csel x11, x10, x11, lo");                              // copy only the populated in-bounds registry prefix
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x12", "_unser_legacy_active", 0);
    emitter.instruction("cbz x12, __rt_unserialize_begin_copy_count");          // ordinary nested hydration snapshots its own registry
    emitter.instruction("mov x10, #-1");                                        // mark a shared legacy registry in the saved count slot
    emitter.instruction("str x10, [sp]");                                       // retain the sharing marker across allocation
    emitter.instruction("mov x11, #0");                                         // a shared registry needs no copied prefix
    emitter.label("__rt_unserialize_begin_copy_count");
    emitter.instruction("str x11, [sp, #8]");                                   // preserve the copy count across allocation
    emitter.instruction("lsl x0, x11, #3");                                     // convert the copied slot count to bytes
    emitter.instruction("add x0, x0, #56");                                     // include the seven-word context header
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the linked reentrant context snapshot
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_context");
    emitter.instruction("ldr x12, [x9]");                                       // load the previous context link
    emitter.instruction("str x12, [x0]");                                       // context.prev = previous context
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_unser_allowed_mode");
    emitter.instruction("ldr x13, [x12]");                                      // load the outer allowed-class mode
    emitter.instruction("str x13, [x0, #8]");                                   // snapshot the outer allowed-class mode
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_unser_allowed_list");
    emitter.instruction("ldr x13, [x12]");                                      // load the outer context-owned allow-list
    emitter.instruction("str x13, [x0, #16]");                                  // move the outer allow-list reference into the snapshot
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_unser_allowed_list_mixed");
    emitter.instruction("ldr x13, [x12]");                                      // load the outer list representation flag
    emitter.instruction("str x13, [x0, #24]");                                  // snapshot the outer list representation flag
    emitter.instruction("ldr x13, [sp]");                                       // recover the outer logical registry count
    emitter.instruction("str x13, [x0, #32]");                                  // snapshot the logical registry count
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_unser_depth");
    emitter.instruction("ldr x13, [x12]");                                      // load the outer recursive parser depth
    emitter.instruction("str x13, [x0, #40]");                                  // snapshot the outer parser depth
    emitter.instruction("ldr x11, [sp, #8]");                                   // recover the bounded registry copy count
    emitter.instruction("str x11, [x0, #48]");                                  // record how many registry slots follow the header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_unser_values");
    emitter.instruction("mov x13, #0");                                         // start copying the populated registry prefix
    emitter.label("__rt_unserialize_begin_copy");
    emitter.instruction("cmp x13, x11");                                        // copied every in-bounds outer registry slot?
    emitter.instruction("b.hs __rt_unserialize_begin_copy_done");               // finish once the used prefix is preserved
    emitter.instruction("ldr x14, [x12, x13, lsl #3]");                         // load one outer reference-registry entry
    emitter.instruction("add x15, x0, #56");                                    // derive the snapshot registry payload base
    emitter.instruction("str x14, [x15, x13, lsl #3]");                         // save the outer reference-registry entry
    emitter.instruction("add x13, x13, #1");                                    // advance to the next populated slot
    emitter.instruction("b __rt_unserialize_begin_copy");                       // continue copying the used registry prefix
    emitter.label("__rt_unserialize_begin_copy_done");
    emitter.instruction("str x0, [x9]");                                        // publish this snapshot as the current context link
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_active");
    emitter.instruction("ldr x10, [x9]");                                       // reload the nesting count after allocation
    emitter.instruction("add x10, x10, #1");                                    // account for the nested parser
    emitter.instruction("str x10, [x9]");                                       // publish the incremented nesting count

    emitter.label("__rt_unserialize_begin_reset");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_allowed_mode");
    emitter.instruction("str xzr, [x9]");                                       // default this call to allow-all until options are installed
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_allowed_list");
    emitter.instruction("str xzr, [x9]");                                       // this call starts without an owned allow-list
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_allowed_list_mixed");
    emitter.instruction("str xzr, [x9]");                                       // default to direct-string list representation
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x10", "_unser_legacy_active", 0);
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_count");
    emitter.instruction("cbnz x10, __rt_unserialize_begin_keep_count");         // nested legacy payloads consume the enclosing reference indices
    emitter.instruction("str xzr, [x9]");                                       // reset this call's reference-registry count
    emitter.label("__rt_unserialize_begin_keep_count");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_depth");
    emitter.instruction("str xzr, [x9]");                                       // reset this call's recursive parser depth
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the caller frame and return address
    emitter.instruction("add sp, sp, #32");                                     // release the begin helper frame
    emitter.instruction("ret");                                                 // enter the new isolated unserialize call

    emitter.label_global("__rt_unserialize_end");
    emitter.instruction("sub sp, sp, #48");                                     // reserve result/context spills plus an aligned helper frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // preserve the caller frame and return address across releases
    emitter.instruction("add x29, sp, #32");                                    // establish a stable frame for restoration
    emitter.instruction("str x0, [sp]");                                        // preserve the parsed Mixed result across cleanup
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_unserialize_promote_legacy_data");
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_unserialize_detach_data");
    crate::codegen_support::abi::emit_store_to_sp(emitter, "x0", 16);
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_allowed_list");
    emitter.instruction("ldr x0, [x9]");                                        // load this call's owned allow-list reference
    emitter.instruction("str xzr, [x9]");                                       // unpublish the list before releasing its ownership
    emitter.instruction("cbz x0, __rt_unserialize_end_list_done");              // skip refcount traffic when no allow-list was installed
    emitter.instruction("bl __rt_decref_array");                                // release this call's allow-list ownership
    emitter.label("__rt_unserialize_end_list_done");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_context");
    emitter.instruction("ldr x10, [x9]");                                       // load the outer snapshot, if this call was reentrant
    emitter.instruction("cbz x10, __rt_unserialize_end_top");                   // top-level completion has no outer state to restore
    emitter.instruction("str x10, [sp, #8]");                                   // preserve the snapshot pointer across heap release
    emitter.instruction("ldr x11, [x10]");                                      // load the previous linked context
    emitter.instruction("str x11, [x9]");                                       // pop the current context snapshot
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_allowed_mode");
    emitter.instruction("ldr x12, [x10, #8]");                                  // recover the outer allowed-class mode
    emitter.instruction("str x12, [x11]");                                      // restore the outer allowed-class mode
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_allowed_list");
    emitter.instruction("ldr x12, [x10, #16]");                                 // recover the outer owned allow-list reference
    emitter.instruction("str x12, [x11]");                                      // republish the outer owned allow-list
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_allowed_list_mixed");
    emitter.instruction("ldr x12, [x10, #24]");                                 // recover the outer list representation flag
    emitter.instruction("str x12, [x11]");                                      // restore the outer list representation flag
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_count");
    emitter.instruction("ldr x12, [x10, #32]");                                 // recover the outer logical registry count
    emitter.instruction("tbnz x12, #63, __rt_unserialize_end_keep_count");      // retain indices added by a nested Serializable callback
    emitter.instruction("str x12, [x11]");                                      // restore the outer logical registry count
    emitter.label("__rt_unserialize_end_keep_count");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_depth");
    emitter.instruction("ldr x12, [x10, #40]");                                 // recover the suspended outer parser depth
    emitter.instruction("str x12, [x11]");                                      // restore the suspended outer parser depth
    emitter.instruction("ldr x12, [x10, #48]");                                 // load the bounded registry snapshot length
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_values");
    emitter.instruction("mov x13, #0");                                         // start restoring the outer registry prefix
    emitter.label("__rt_unserialize_end_copy");
    emitter.instruction("cmp x13, x12");                                        // restored every snapshotted registry slot?
    emitter.instruction("b.hs __rt_unserialize_end_copy_done");                 // finish when the full used prefix is live again
    emitter.instruction("add x14, x10, #56");                                   // derive the snapshot registry payload base
    emitter.instruction("ldr x15, [x14, x13, lsl #3]");                         // load one saved outer registry entry
    emitter.instruction("str x15, [x11, x13, lsl #3]");                         // restore the outer reference-registry entry
    emitter.instruction("add x13, x13, #1");                                    // advance to the next saved slot
    emitter.instruction("b __rt_unserialize_end_copy");                         // continue restoring the used registry prefix
    emitter.label("__rt_unserialize_end_copy_done");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_active");
    emitter.instruction("ldr x11, [x9]");                                       // load the active nesting count
    emitter.instruction("sub x11, x11, #1");                                    // account for the completed nested parser
    emitter.instruction("str x11, [x9]");                                       // publish the decremented nesting count
    emitter.instruction("ldr x0, [sp, #8]");                                    // pass the consumed snapshot to heap_free
    emitter.instruction("bl __rt_heap_free");                                   // release the temporary reentrancy snapshot
    emitter.instruction("b __rt_unserialize_end_return");                       // preserve the restored outer context

    emitter.label("__rt_unserialize_end_top");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_allowed_mode");
    emitter.instruction("str xzr, [x9]");                                       // clear the completed top-level policy mode
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_allowed_list_mixed");
    emitter.instruction("str xzr, [x9]");                                       // clear the completed list representation flag
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_count");
    emitter.instruction("str xzr, [x9]");                                       // retire the completed top-level registry
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_depth");
    emitter.instruction("str xzr, [x9]");                                       // leave no parser depth behind after completion
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_active");
    emitter.instruction("str xzr, [x9]");                                       // mark the unserialize runtime idle
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_context");
    emitter.instruction("str xzr, [x9]");                                       // leave no linked snapshot after top-level completion
    emitter.label("__rt_unserialize_end_return");
    crate::codegen_support::abi::emit_load_temporary_stack_slot(emitter, "x0", 0);
    crate::codegen_support::abi::emit_load_temporary_stack_slot(emitter, "x1", 16);
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_unserialize_finish_data");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the caller frame and return address
    emitter.instruction("add sp, sp, #48");                                     // release the end helper frame
    emitter.instruction("ret");                                                 // return the unchanged parse result
}

/// Emits the x86_64 begin/end helpers that isolate one active unserialize call.
///
/// This is the SysV counterpart of [`emit_unserialize_context_aarch64`], with the
/// same linked snapshot and allow-list ownership contract.
pub(super) fn emit_unserialize_context_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize context begin/end ---");
    emitter.label_global("__rt_unserialize_begin");
    emitter.instruction("push rbp");                                            // preserve the caller frame across context allocation
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame for snapshot sizing
    emitter.instruction("sub rsp, 32");                                         // reserve logical-count and copy-count spills
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_active]");            // load the active unserialize nesting count
    emitter.instruction("test r10, r10");                                       // is another parser already active?
    emitter.instruction("jnz __rt_unserialize_begin_nested_x");                 // snapshot the outer call before resetting globals
    emitter.instruction("mov QWORD PTR [rip + _unser_active], 1");              // mark the top-level parser active
    // -- release what a parse abandoned without unwinding left linked (see the AArch64 variant) --
    emitter.instruction("mov rax, QWORD PTR [rip + _unser_allowed_list]");      // load a stale published allow-list, if any
    emitter.instruction("test rax, rax");                                       // was an allow-list left published?
    emitter.instruction("jz __rt_unserialize_begin_drain_x");                   // no stale allow-list was left published
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_list], 0");        // unpublish the stale allow-list before releasing it
    emitter.instruction("call __rt_decref_array");                              // release the stale allow-list ownership
    emitter.label("__rt_unserialize_begin_drain_x");
    emitter.instruction("mov rax, QWORD PTR [rip + _unser_context]");           // load a stale snapshot link, if any
    emitter.instruction("test rax, rax");                                       // is a stale snapshot still linked?
    emitter.instruction("jz __rt_unserialize_begin_reset_x");                   // no stale snapshot is left: initialize the fresh state
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the stale snapshot's previous link
    emitter.instruction("mov QWORD PTR [rip + _unser_context], r10");           // unlink the stale snapshot
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the unlinked snapshot across the list release
    emitter.instruction("mov rax, QWORD PTR [rax + 16]");                       // load the allow-list the snapshot owns
    emitter.instruction("test rax, rax");                                       // did the suspended call own an allow-list?
    emitter.instruction("jz __rt_unserialize_begin_drain_free_x");              // the suspended call had no allow-list
    emitter.instruction("call __rt_decref_array");                              // release the snapshot's allow-list ownership
    emitter.label("__rt_unserialize_begin_drain_free_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the unlinked stale snapshot
    emitter.instruction("call __rt_heap_free");                                 // release the stale snapshot storage
    emitter.instruction("jmp __rt_unserialize_begin_drain_x");                  // continue with the next stale link

    emitter.label("__rt_unserialize_begin_nested_x");
    emitter.instruction("cmp r10, 256");                                        // has reentrant parser nesting reached its hard limit?
    emitter.instruction("jae __rt_unser_depth_fatal_x");                        // reject another snapshot before allocating bounded heap state
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_count]");             // load the outer registry's logical value count
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // preserve the logical count across context allocation
    emitter.instruction("mov r11, 65536");                                      // materialize the fixed registry capacity
    emitter.instruction("cmp r10, r11");                                        // does the logical count exceed the physical registry?
    emitter.instruction("cmovb r11, r10");                                      // copy only the populated in-bounds registry prefix
    emitter.instruction("cmp QWORD PTR [rip + _unser_legacy_active], 0");       // distinguish shared legacy payloads from ordinary nesting
    emitter.instruction("je __rt_unserialize_begin_copy_count_x");              // ordinary calls preserve their registry prefix
    emitter.instruction("mov QWORD PTR [rbp - 8], -1");                         // mark a shared registry in the saved count slot
    emitter.instruction("xor r11d, r11d");                                      // shared references remain in the live table
    emitter.label("__rt_unserialize_begin_copy_count_x");
    emitter.instruction("mov QWORD PTR [rbp - 16], r11");                       // preserve the copy count across allocation
    emitter.instruction("mov rax, r11");                                        // start computing the snapshot allocation size
    emitter.instruction("shl rax, 3");                                          // convert copied slots to bytes
    emitter.instruction("add rax, 56");                                         // include the seven-word context header
    emitter.instruction("call __rt_heap_alloc");                                // allocate the linked reentrant context snapshot
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_context]");           // load the previous context link
    emitter.instruction("mov QWORD PTR [rax], r10");                            // context.prev = previous context
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_allowed_mode]");      // load the outer allowed-class mode
    emitter.instruction("mov QWORD PTR [rax + 8], r10");                        // snapshot the outer allowed-class mode
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_allowed_list]");      // load the outer context-owned allow-list
    emitter.instruction("mov QWORD PTR [rax + 16], r10");                       // move the outer allow-list reference into the snapshot
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_allowed_list_mixed]"); // load the outer list representation flag
    emitter.instruction("mov QWORD PTR [rax + 24], r10");                       // snapshot the outer list representation flag
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // recover the outer logical registry count
    emitter.instruction("mov QWORD PTR [rax + 32], r10");                       // snapshot the logical registry count
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_depth]");             // load the outer recursive parser depth
    emitter.instruction("mov QWORD PTR [rax + 40], r10");                       // snapshot the outer parser depth
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // recover the bounded registry copy count
    emitter.instruction("mov QWORD PTR [rax + 48], r11");                       // record how many registry slots follow the header
    emitter.instruction("lea rdx, [rip + _unser_values]");                      // load the outer reference-registry base
    emitter.instruction("xor r10d, r10d");                                      // start copying the populated registry prefix
    emitter.label("__rt_unserialize_begin_copy_x");
    emitter.instruction("cmp r10, r11");                                        // copied every in-bounds outer registry slot?
    emitter.instruction("jae __rt_unserialize_begin_copy_done_x");              // finish once the used prefix is preserved
    emitter.instruction("mov rcx, QWORD PTR [rdx + r10 * 8]");                  // load one outer reference-registry entry
    emitter.instruction("mov QWORD PTR [rax + r10 * 8 + 56], rcx");             // save the outer reference-registry entry
    emitter.instruction("add r10, 1");                                          // advance to the next populated slot
    emitter.instruction("jmp __rt_unserialize_begin_copy_x");                   // continue copying the used registry prefix
    emitter.label("__rt_unserialize_begin_copy_done_x");
    emitter.instruction("mov QWORD PTR [rip + _unser_context], rax");           // publish this snapshot as the current context link
    emitter.instruction("add QWORD PTR [rip + _unser_active], 1");              // account for the nested parser

    emitter.label("__rt_unserialize_begin_reset_x");
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_mode], 0");        // default this call to allow-all until options are installed
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_list], 0");        // this call starts without an owned allow-list
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_list_mixed], 0");  // default to direct-string list representation
    emitter.instruction("cmp QWORD PTR [rip + _unser_legacy_active], 0");       // nested legacy payloads share reference numbering
    emitter.instruction("jne __rt_unserialize_begin_keep_count_x");             // preserve the enclosing live reference count
    emitter.instruction("mov QWORD PTR [rip + _unser_count], 0");               // reset this call's reference-registry count
    emitter.label("__rt_unserialize_begin_keep_count_x");
    emitter.instruction("mov QWORD PTR [rip + _unser_depth], 0");               // reset this call's recursive parser depth
    emitter.instruction("leave");                                               // restore the caller frame after begin setup
    emitter.instruction("ret");                                                 // enter the new isolated unserialize call

    emitter.label_global("__rt_unserialize_end");
    emitter.instruction("push rbp");                                            // preserve the caller frame across cleanup calls
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame for result/context spills
    emitter.instruction("sub rsp, 32");                                         // reserve aligned spills for the result and snapshot pointer
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // preserve the parsed Mixed result across cleanup
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_unserialize_promote_legacy_data");
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_unserialize_detach_data");
    crate::codegen_support::abi::store_at_offset(emitter, "rax", 24);
    emitter.instruction("mov rax, QWORD PTR [rip + _unser_allowed_list]");      // load this call's owned allow-list reference
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_list], 0");        // unpublish the list before releasing its ownership
    emitter.instruction("test rax, rax");                                       // was an allow-list installed for this call?
    emitter.instruction("jz __rt_unserialize_end_list_done_x");                 // skip refcount traffic when no list was installed
    emitter.instruction("call __rt_decref_array");                              // release this call's allow-list ownership
    emitter.label("__rt_unserialize_end_list_done_x");
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_context]");           // load the outer snapshot, if this call was reentrant
    emitter.instruction("test r10, r10");                                       // does an outer parser need restoration?
    emitter.instruction("jz __rt_unserialize_end_top_x");                       // top-level completion has no outer state
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // preserve the snapshot pointer across heap release
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load the previous linked context
    emitter.instruction("mov QWORD PTR [rip + _unser_context], r11");           // pop the current context snapshot
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");                        // recover the outer allowed-class mode
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_mode], r11");      // restore the outer allowed-class mode
    emitter.instruction("mov r11, QWORD PTR [r10 + 16]");                       // recover the outer owned allow-list reference
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_list], r11");      // republish the outer owned allow-list
    emitter.instruction("mov r11, QWORD PTR [r10 + 24]");                       // recover the outer list representation flag
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_list_mixed], r11"); // restore the outer list representation flag
    emitter.instruction("mov r11, QWORD PTR [r10 + 32]");                       // recover the outer logical registry count
    emitter.instruction("test r11, r11");                                       // negative counts mark a shared legacy registry
    emitter.instruction("js __rt_unserialize_end_keep_count_x");                // retain reference indices consumed by the nested payload
    emitter.instruction("mov QWORD PTR [rip + _unser_count], r11");             // restore the outer logical registry count
    emitter.label("__rt_unserialize_end_keep_count_x");
    emitter.instruction("mov r11, QWORD PTR [r10 + 40]");                       // recover the suspended outer parser depth
    emitter.instruction("mov QWORD PTR [rip + _unser_depth], r11");             // restore the suspended outer parser depth
    emitter.instruction("mov r11, QWORD PTR [r10 + 48]");                       // load the bounded registry snapshot length
    emitter.instruction("lea rdx, [rip + _unser_values]");                      // load the active reference-registry base
    emitter.instruction("xor ecx, ecx");                                        // start restoring the outer registry prefix
    emitter.label("__rt_unserialize_end_copy_x");
    emitter.instruction("cmp rcx, r11");                                        // restored every snapshotted registry slot?
    emitter.instruction("jae __rt_unserialize_end_copy_done_x");                // finish when the full used prefix is live again
    emitter.instruction("mov r8, QWORD PTR [r10 + rcx * 8 + 56]");              // load one saved outer registry entry
    emitter.instruction("mov QWORD PTR [rdx + rcx * 8], r8");                   // restore the outer reference-registry entry
    emitter.instruction("add rcx, 1");                                          // advance to the next saved slot
    emitter.instruction("jmp __rt_unserialize_end_copy_x");                     // continue restoring the used registry prefix
    emitter.label("__rt_unserialize_end_copy_done_x");
    emitter.instruction("sub QWORD PTR [rip + _unser_active], 1");              // account for the completed nested parser
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // pass the consumed snapshot to heap_free
    emitter.instruction("call __rt_heap_free");                                 // release the temporary reentrancy snapshot
    emitter.instruction("jmp __rt_unserialize_end_return_x");                   // preserve the restored outer context

    emitter.label("__rt_unserialize_end_top_x");
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_mode], 0");        // clear the completed top-level policy mode
    emitter.instruction("mov QWORD PTR [rip + _unser_allowed_list_mixed], 0");  // clear the completed list representation flag
    emitter.instruction("mov QWORD PTR [rip + _unser_count], 0");               // retire the completed top-level registry
    emitter.instruction("mov QWORD PTR [rip + _unser_depth], 0");               // leave no parser depth behind after completion
    emitter.instruction("mov QWORD PTR [rip + _unser_active], 0");              // mark the unserialize runtime idle
    emitter.instruction("mov QWORD PTR [rip + _unser_context], 0");             // leave no linked snapshot after top-level completion
    emitter.label("__rt_unserialize_end_return_x");
    crate::codegen_support::abi::load_at_offset(emitter, "rdi", 8);
    crate::codegen_support::abi::load_at_offset(emitter, "rsi", 24);
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_unserialize_finish_data");
    emitter.instruction("leave");                                               // restore the caller frame and stack
    emitter.instruction("ret");                                                 // return the unchanged parse result
}
