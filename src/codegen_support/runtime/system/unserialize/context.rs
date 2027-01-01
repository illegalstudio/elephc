//! Purpose:
//! Emits per-call unserialize context lifecycle helpers for both supported architectures.
//!
//! Called from:
//! - `super::emit_unserialize()` between recursive decoding and object-storage helpers.
//!
//! Key details:
//! - Begin and end snapshot policy and depth; modern calls also snapshot the reference registry,
//!   its home records and the `R:` mark bound, and start with a bound of their own.
//! - A negative saved count marks legacy sharing, whose owners survive until the outer decode ends.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;

/// Emits the AArch64 begin/end helpers that isolate one active unserialize call.
///
/// Nested calls snapshot the outer policy and parser depth into a linked heap
/// context. Modern hooks also copy populated reference slots and their home records; legacy hooks share them. The end helper preserves the parsed result,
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
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_keeps_values");
    emitter.instruction("str xzr, [x9]");                                       // scalars are kept only once an R: is found
    crate::codegen_support::abi::emit_store_zero_to_symbol(emitter, "_unser_max_target", 0);
    emitter.instruction("bl __rt_unser_registry_init");                         // a top-level call starts on the static registry
    emitter.instruction("b __rt_unserialize_begin_reset");                      // initialize the fresh per-call state

    emitter.label("__rt_unserialize_begin_nested");
    emitter.instruction("cmp x10, #256");                                       // has reentrant parser nesting reached its hard limit?
    emitter.instruction("b.lo __rt_unserialize_begin_nested_in_budget");        // keep the conditional branch inside the context helper atom
    emitter.instruction("b __rt_unser_depth_fatal");                            // reject another snapshot through the shared fatal path
    emitter.label("__rt_unserialize_begin_nested_in_budget");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_count");
    emitter.instruction("ldr x10, [x9]");                                       // load the outer registry's logical value count
    emitter.instruction("str x10, [sp]");                                       // preserve the logical count across context allocation
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x11", "_unser_max_target", 0);
    emitter.instruction("cmp x10, x11");                                        // do pending R: marks reach past the count?
    emitter.instruction("csel x10, x10, x11, gt");                              // the snapshot must keep them too
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_cap");
    emitter.instruction("ldr x11, [x11]");                                      // materialize the fixed registry capacity
    emitter.instruction("cmp x10, x11");                                        // does the logical count exceed the physical registry?
    emitter.instruction("csel x11, x10, x11, lo");                              // copy only the populated in-bounds registry prefix
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x12", "_unser_legacy_active", 0);
    emitter.instruction("cbz x12, __rt_unserialize_begin_copy_count");          // ordinary nested hydration snapshots its own registry
    emitter.instruction("mov x10, #-1");                                        // mark a shared legacy registry in the saved count slot
    emitter.instruction("str x10, [sp]");                                       // retain the sharing marker across allocation
    emitter.instruction("mov x11, #0");                                         // a shared registry needs no copied prefix
    emitter.label("__rt_unserialize_begin_copy_count");
    emitter.instruction("str x11, [sp, #8]");                                   // preserve the copy count across allocation
    emitter.instruction("mov x0, #40");                                         // each copied slot holds a registry word and a four-word home record
    emitter.instruction("mul x0, x11, x0");                                     // convert the copied slot count to bytes
    emitter.instruction("add x0, x0, #72");                                     // include the eight-word header and the trailing mark bound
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
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_unser_values_ptr");
    emitter.instruction("ldr x12, [x12]");                                      // current values buffer
    emitter.instruction("mov x13, #0");                                         // start copying the populated registry prefix
    emitter.label("__rt_unserialize_begin_copy");
    emitter.instruction("cmp x13, x11");                                        // copied every in-bounds outer registry slot?
    emitter.instruction("b.hs __rt_unserialize_begin_copy_done");               // finish once the used prefix is preserved
    emitter.instruction("ldr x14, [x12, x13, lsl #3]");                         // load one outer reference-registry entry
    emitter.instruction("add x15, x0, #64");                                    // derive the snapshot registry payload base
    emitter.instruction("str x14, [x15, x13, lsl #3]");                         // save the outer reference-registry entry
    emitter.instruction("add x13, x13, #1");                                    // advance to the next populated slot
    emitter.instruction("b __rt_unserialize_begin_copy");                       // continue copying the used registry prefix
    emitter.label("__rt_unserialize_begin_copy_done");

    // -- the home records follow the slots: a nested call overwrites them too --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_unser_homes_ptr");
    emitter.instruction("ldr x12, [x12]");                                      // current homes buffer
    emitter.instruction("add x15, x0, #64");                                    // snapshot registry payload base
    emitter.instruction("add x15, x15, x11, lsl #3");                           // home records follow the copied slots
    emitter.instruction("lsl x11, x11, #2");                                    // four words per home record
    emitter.instruction("mov x13, #0");                                         // start copying the home records
    emitter.label("__rt_unserialize_begin_homes");
    emitter.instruction("cmp x13, x11");                                        // copied every home word?
    emitter.instruction("b.hs __rt_unserialize_begin_homes_done");              // finish once every record is preserved
    emitter.instruction("ldr x14, [x12, x13, lsl #3]");                         // load one outer home word
    emitter.instruction("str x14, [x15, x13, lsl #3]");                         // save it
    emitter.instruction("add x13, x13, #1");                                    // advance to the next word
    emitter.instruction("b __rt_unserialize_begin_homes");                      // continue copying the home records
    emitter.label("__rt_unserialize_begin_homes_done");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_unser_max_target", 0);
    emitter.instruction("str x12, [x15, x11, lsl #3]");                         // the outer R: mark bound follows the home records
    abi::emit_load_symbol_to_reg(emitter, "x12", "_unser_rebound", 0);
    emitter.instruction("str x12, [x0, #56]");                                  // the outer table, restored at the end
    emitter.instruction("ldr x12, [x0, #32]");                                  // saved count, negative when the registry is shared
    emitter.instruction("tbnz x12, #63, __rt_unserialize_begin_rebound_kept"); // a shared registry keeps its table
    abi::emit_store_zero_to_symbol(emitter, "_unser_rebound", 0);
    abi::emit_store_zero_to_symbol(emitter, "_unser_max_target", 0);
    emitter.label("__rt_unserialize_begin_rebound_kept");
    // the symbol loads above borrowed x9
    abi::emit_symbol_address(emitter, "x9", "_unser_context");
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
    emitter.instruction("cbnz x10, __rt_unserialize_begin_root_placed");         // a shared registry keeps its records
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_homes_ptr");
    emitter.instruction("ldr x11, [x11]");                                      // current homes buffer
    emitter.instruction("str xzr, [x11]");                                      // the root is read from no place
    emitter.label("__rt_unserialize_begin_root_placed");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_root_unnumbered");
    emitter.instruction("ldr x10, [x11]");                                      // is the root array left out of the numbering?
    emitter.instruction("str xzr, [x11]");                                      // the mark applies to this call only
    emitter.instruction("ldr x12, [x9]");                                       // reload this call's reference count
    emitter.instruction("sub x12, x12, x10");                                   // step back one so the root array takes no slot
    emitter.instruction("str x12, [x9]");                                       // publish the starting count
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
    emitter.instruction("ldr x12, [x10, #32]");                                 // saved count
    emitter.instruction("tbnz x12, #63, __rt_unserialize_end_rebound_kept");   // a shared registry keeps its table
    abi::emit_load_symbol_to_reg(emitter, "x0", "_unser_rebound", 0);
    emitter.instruction("cbz x0, __rt_unserialize_end_rebound_restore");       // this call rebound no place
    emitter.instruction("bl __rt_hash_free_deep");                              // release this call's table
    emitter.label("__rt_unserialize_end_rebound_restore");
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the snapshot
    emitter.instruction("ldr x12, [x10, #56]");                                 // outer table
    abi::emit_store_reg_to_symbol(emitter, "x12", "_unser_rebound", 0);
    emitter.label("__rt_unserialize_end_rebound_kept");
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the snapshot
    emitter.instruction("ldr x12, [x10, #48]");                                 // reload the snapshot length
    emitter.instruction("ldr x12, [x10, #48]");                                 // load the bounded registry snapshot length
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_values_ptr");
    emitter.instruction("ldr x11, [x11]");                                      // current values buffer
    emitter.instruction("mov x13, #0");                                         // start restoring the outer registry prefix
    emitter.label("__rt_unserialize_end_copy");
    emitter.instruction("cmp x13, x12");                                        // restored every snapshotted registry slot?
    emitter.instruction("b.hs __rt_unserialize_end_copy_done");                 // finish when the full used prefix is live again
    emitter.instruction("add x14, x10, #64");                                   // derive the snapshot registry payload base
    emitter.instruction("ldr x15, [x14, x13, lsl #3]");                         // load one saved outer registry entry
    emitter.instruction("str x15, [x11, x13, lsl #3]");                         // restore the outer reference-registry entry
    emitter.instruction("add x13, x13, #1");                                    // advance to the next saved slot
    emitter.instruction("b __rt_unserialize_end_copy");                         // continue restoring the used registry prefix
    emitter.label("__rt_unserialize_end_copy_done");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_unser_homes_ptr");
    emitter.instruction("ldr x11, [x11]");                                      // current homes buffer
    emitter.instruction("add x14, x10, #64");                                   // snapshot registry payload base
    emitter.instruction("add x14, x14, x12, lsl #3");                           // saved home records follow the slots
    emitter.instruction("lsl x12, x12, #2");                                    // four words per home record
    emitter.instruction("mov x13, #0");                                         // start restoring the home records
    emitter.label("__rt_unserialize_end_homes");
    emitter.instruction("cmp x13, x12");                                        // restored every home word?
    emitter.instruction("b.hs __rt_unserialize_end_homes_done");                // finish once every record is live again
    emitter.instruction("ldr x15, [x14, x13, lsl #3]");                         // load one saved home word
    emitter.instruction("str x15, [x11, x13, lsl #3]");                         // restore it
    emitter.instruction("add x13, x13, #1");                                    // advance to the next word
    emitter.instruction("b __rt_unserialize_end_homes");                        // continue restoring the home records
    emitter.label("__rt_unserialize_end_homes_done");
    emitter.instruction("ldr x15, [x10, #32]");                                 // saved count
    emitter.instruction("tbnz x15, #63, __rt_unserialize_end_bound_kept");      // a shared registry keeps its mark bound
    emitter.instruction("ldr x15, [x14, x12, lsl #3]");                         // the outer R: mark bound
    abi::emit_store_reg_to_symbol(emitter, "x15", "_unser_max_target", 0);
    emitter.label("__rt_unserialize_end_bound_kept");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_unser_active");
    emitter.instruction("ldr x11, [x9]");                                       // load the active nesting count
    emitter.instruction("sub x11, x11, #1");                                    // account for the completed nested parser
    emitter.instruction("str x11, [x9]");                                       // publish the decremented nesting count
    emitter.instruction("ldr x0, [sp, #8]");                                    // pass the consumed snapshot to heap_free
    emitter.instruction("bl __rt_heap_free");                                   // release the temporary reentrancy snapshot
    emitter.instruction("b __rt_unserialize_end_return");                       // preserve the restored outer context

    emitter.label("__rt_unserialize_end_top");
    emitter.instruction("bl __rt_unser_registry_release");                      // free the registry a large payload grew
    abi::emit_load_symbol_to_reg(emitter, "x0", "_unser_rebound", 0);
    emitter.instruction("cbz x0, __rt_unserialize_end_top_rebound");           // no place was rebound
    abi::emit_store_zero_to_symbol(emitter, "_unser_rebound", 0);
    emitter.instruction("bl __rt_hash_free_deep");                              // release the table
    emitter.label("__rt_unserialize_end_top_rebound");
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
    emitter.instruction("mov QWORD PTR [rip + _unser_keeps_values], 0");        // scalars are kept only once an R: is found
    crate::codegen_support::abi::emit_store_zero_to_symbol(emitter, "_unser_max_target", 0);
    emitter.instruction("call __rt_unser_registry_init");                       // a top-level call starts on the static registry
    emitter.instruction("jmp __rt_unserialize_begin_reset_x");                  // initialize the fresh per-call state

    emitter.label("__rt_unserialize_begin_nested_x");
    emitter.instruction("cmp r10, 256");                                        // has reentrant parser nesting reached its hard limit?
    emitter.instruction("jae __rt_unser_depth_fatal_x");                        // reject another snapshot before allocating bounded heap state
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_count]");             // load the outer registry's logical value count
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // preserve the logical count across context allocation
    emitter.instruction("mov r11, QWORD PTR [rip + _unser_max_target]");        // highest pending R: mark
    emitter.instruction("cmp r10, r11");                                        // do pending marks reach past the count?
    emitter.instruction("cmovl r10, r11");                                      // the snapshot must keep them too
    emitter.instruction("mov r11, QWORD PTR [rip + _unser_cap]");               // materialize the fixed registry capacity
    emitter.instruction("cmp r10, r11");                                        // does the logical count exceed the physical registry?
    emitter.instruction("cmovb r11, r10");                                      // copy only the populated in-bounds registry prefix
    emitter.instruction("cmp QWORD PTR [rip + _unser_legacy_active], 0");       // distinguish shared legacy payloads from ordinary nesting
    emitter.instruction("je __rt_unserialize_begin_copy_count_x");              // ordinary calls preserve their registry prefix
    emitter.instruction("mov QWORD PTR [rbp - 8], -1");                         // mark a shared registry in the saved count slot
    emitter.instruction("xor r11d, r11d");                                      // shared references remain in the live table
    emitter.label("__rt_unserialize_begin_copy_count_x");
    emitter.instruction("mov QWORD PTR [rbp - 16], r11");                       // preserve the copy count across allocation
    emitter.instruction("mov rax, r11");                                        // start computing the snapshot allocation size
    emitter.instruction("imul rax, rax, 40");                                   // a registry word and a four-word home record per copied slot
    emitter.instruction("add rax, 72");                                         // include the eight-word header and the trailing mark bound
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
    emitter.instruction("mov rdx, QWORD PTR [rip + _unser_values_ptr]");        // load the outer reference-registry base
    emitter.instruction("xor r10d, r10d");                                      // start copying the populated registry prefix
    emitter.label("__rt_unserialize_begin_copy_x");
    emitter.instruction("cmp r10, r11");                                        // copied every in-bounds outer registry slot?
    emitter.instruction("jae __rt_unserialize_begin_copy_done_x");              // finish once the used prefix is preserved
    emitter.instruction("mov rcx, QWORD PTR [rdx + r10 * 8]");                  // load one outer reference-registry entry
    emitter.instruction("mov QWORD PTR [rax + r10 * 8 + 64], rcx");             // save the outer reference-registry entry
    emitter.instruction("add r10, 1");                                          // advance to the next populated slot
    emitter.instruction("jmp __rt_unserialize_begin_copy_x");                   // continue copying the used registry prefix
    emitter.label("__rt_unserialize_begin_copy_done_x");

    // -- the home records follow the slots: a nested call overwrites them too --
    emitter.instruction("mov rdx, QWORD PTR [rip + _unser_homes_ptr]");         // outer home records
    emitter.instruction("lea r8, [rax + r11 * 8 + 64]");                        // home records follow the copied slots
    emitter.instruction("shl r11, 2");                                          // four words per home record
    emitter.instruction("xor r10d, r10d");                                      // start copying the home records
    emitter.label("__rt_unserialize_begin_homes_x");
    emitter.instruction("cmp r10, r11");                                        // copied every home word?
    emitter.instruction("jae __rt_unserialize_begin_homes_done_x");             // finish once every record is preserved
    emitter.instruction("mov rcx, QWORD PTR [rdx + r10 * 8]");                  // load one outer home word
    emitter.instruction("mov QWORD PTR [r8 + r10 * 8], rcx");                   // save it
    emitter.instruction("add r10, 1");                                          // advance to the next word
    emitter.instruction("jmp __rt_unserialize_begin_homes_x");                  // continue copying the home records
    emitter.label("__rt_unserialize_begin_homes_done_x");
    emitter.instruction("mov rcx, QWORD PTR [rip + _unser_max_target]");        // outer R: mark bound
    emitter.instruction("mov QWORD PTR [r8 + r11 * 8], rcx");                   // it follows the home records
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_rebound]");           // the outer table, restored at the end
    emitter.instruction("mov QWORD PTR [rax + 56], r10");                       // keep it in the snapshot
    emitter.instruction("cmp QWORD PTR [rax + 32], 0");                         // a negative saved count marks a shared registry
    emitter.instruction("jl __rt_unserialize_begin_rebound_kept_x");           // which keeps its table
    emitter.instruction("mov QWORD PTR [rip + _unser_rebound], 0");             // a nested call starts without one
    emitter.instruction("mov QWORD PTR [rip + _unser_max_target], 0");          // and with its own R: mark bound
    emitter.label("__rt_unserialize_begin_rebound_kept_x");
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
    emitter.instruction("cmp QWORD PTR [rip + _unser_legacy_active], 0");       // does a shared registry keep its records?
    emitter.instruction("jne __rt_unserialize_begin_root_placed_x");            // yes
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_homes_ptr]");         // current homes buffer
    emitter.instruction("mov QWORD PTR [r10], 0");                              // the root is read from no place
    emitter.label("__rt_unserialize_begin_root_placed_x");
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_root_unnumbered]");   // is the root array left out of the numbering?
    emitter.instruction("mov QWORD PTR [rip + _unser_root_unnumbered], 0");     // the mark applies to this call only
    emitter.instruction("sub QWORD PTR [rip + _unser_count], r10");             // step back one so the root array takes no slot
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
    emitter.instruction("cmp QWORD PTR [r10 + 32], 0");                         // a negative saved count marks a shared registry
    emitter.instruction("jl __rt_unserialize_end_rebound_kept_x");             // which keeps its table
    emitter.instruction("mov rax, QWORD PTR [rip + _unser_rebound]");           // this call's table
    emitter.instruction("test rax, rax");                                       // did it rebind a place?
    emitter.instruction("jz __rt_unserialize_end_rebound_restore_x");          // no
    emitter.instruction("call __rt_hash_free_deep");                            // release it
    emitter.label("__rt_unserialize_end_rebound_restore_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the snapshot
    emitter.instruction("mov r11, QWORD PTR [r10 + 56]");                       // outer table
    emitter.instruction("mov QWORD PTR [rip + _unser_rebound], r11");           // restore it
    emitter.label("__rt_unserialize_end_rebound_kept_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the snapshot
    emitter.instruction("mov r11, QWORD PTR [r10 + 48]");                       // load the bounded registry snapshot length
    emitter.instruction("mov rdx, QWORD PTR [rip + _unser_values_ptr]");        // load the active reference-registry base
    emitter.instruction("xor ecx, ecx");                                        // start restoring the outer registry prefix
    emitter.label("__rt_unserialize_end_copy_x");
    emitter.instruction("cmp rcx, r11");                                        // restored every snapshotted registry slot?
    emitter.instruction("jae __rt_unserialize_end_copy_done_x");                // finish when the full used prefix is live again
    emitter.instruction("mov r8, QWORD PTR [r10 + rcx * 8 + 64]");              // load one saved outer registry entry
    emitter.instruction("mov QWORD PTR [rdx + rcx * 8], r8");                   // restore the outer reference-registry entry
    emitter.instruction("add rcx, 1");                                          // advance to the next saved slot
    emitter.instruction("jmp __rt_unserialize_end_copy_x");                     // continue restoring the used registry prefix
    emitter.label("__rt_unserialize_end_copy_done_x");
    emitter.instruction("mov rdx, QWORD PTR [rip + _unser_homes_ptr]");         // active home records
    emitter.instruction("lea r9, [r10 + r11 * 8 + 64]");                        // saved home records follow the slots
    emitter.instruction("shl r11, 2");                                          // four words per home record
    emitter.instruction("xor ecx, ecx");                                        // start restoring the home records
    emitter.label("__rt_unserialize_end_homes_x");
    emitter.instruction("cmp rcx, r11");                                        // restored every home word?
    emitter.instruction("jae __rt_unserialize_end_homes_done_x");               // finish once every record is live again
    emitter.instruction("mov r8, QWORD PTR [r9 + rcx * 8]");                    // load one saved home word
    emitter.instruction("mov QWORD PTR [rdx + rcx * 8], r8");                   // restore it
    emitter.instruction("add rcx, 1");                                          // advance to the next word
    emitter.instruction("jmp __rt_unserialize_end_homes_x");                    // continue restoring the home records
    emitter.label("__rt_unserialize_end_homes_done_x");
    emitter.instruction("cmp QWORD PTR [r10 + 32], 0");                         // a negative saved count marks a shared registry
    emitter.instruction("jl __rt_unserialize_end_bound_kept_x");                // which keeps its mark bound
    emitter.instruction("mov r8, QWORD PTR [r9 + r11 * 8]");                    // the outer R: mark bound
    emitter.instruction("mov QWORD PTR [rip + _unser_max_target], r8");         // restore it
    emitter.label("__rt_unserialize_end_bound_kept_x");
    emitter.instruction("sub QWORD PTR [rip + _unser_active], 1");              // account for the completed nested parser
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // pass the consumed snapshot to heap_free
    emitter.instruction("call __rt_heap_free");                                 // release the temporary reentrancy snapshot
    emitter.instruction("jmp __rt_unserialize_end_return_x");                   // preserve the restored outer context

    emitter.label("__rt_unserialize_end_top_x");
    emitter.instruction("call __rt_unser_registry_release");                    // free the registry a large payload grew
    emitter.instruction("mov rax, QWORD PTR [rip + _unser_rebound]");           // table of this call
    emitter.instruction("test rax, rax");                                       // was a place rebound?
    emitter.instruction("jz __rt_unserialize_end_top_rebound_x");              // no
    emitter.instruction("mov QWORD PTR [rip + _unser_rebound], 0");             // unpublish it
    emitter.instruction("call __rt_hash_free_deep");                            // release it
    emitter.label("__rt_unserialize_end_top_rebound_x");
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
