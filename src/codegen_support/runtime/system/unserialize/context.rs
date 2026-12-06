//! Purpose:
//! Emits per-call unserialize context lifecycle helpers for both supported architectures.
//!
//! Called from:
//! - `super::emit_unserialize()` between recursive decoding and object-storage helpers.
//!
//! Key details:
//! - Begin and end snapshot policy and depth; modern calls also snapshot the reference registry.
//! - A negative saved count marks legacy sharing, whose owners survive until the outer decode ends.

use crate::codegen_support::emit::Emitter;
use elephc_memoir::scoped_owners::{self, UnserializeStateField as State};
use elephc_memoir::values::{
    reference_registry,
    reference_snapshot,
    wire_reference_state::{self, WireReferenceStateField as WireState},
};

pub(super) const SNAPSHOT: reference_snapshot::Storage<'static> =
    reference_registry::snapshot_storage();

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
    scoped_owners::emit_load_unserialize_state(emitter, State::Active, "x10");
    emitter.instruction("cbnz x10, __rt_unserialize_begin_nested");             // snapshot state only when a parser is already active
    emitter.instruction("mov x10, #1");                                         // mark the top-level parser active
    scoped_owners::emit_store_unserialize_state(emitter, State::Active, "x10");
    emitter.instruction("b __rt_unserialize_begin_reset");                      // initialize the fresh per-call state

    emitter.label("__rt_unserialize_begin_nested");
    emitter.instruction("cmp x10, #256");                                       // has reentrant parser nesting reached its hard limit?
    emitter.instruction("b.lo __rt_unserialize_begin_nested_in_budget");        // keep the conditional branch inside the context helper atom
    emitter.instruction("b __rt_unser_depth_fatal");                            // reject another snapshot through the shared fatal path
    emitter.label("__rt_unserialize_begin_nested_in_budget");
    SNAPSHOT.emit_prepare_prefix(emitter, "__rt_unserialize_begin_copy_count");
    SNAPSHOT.emit_push(emitter);
    scoped_owners::emit_load_unserialize_state(emitter, State::Active, "x10");
    emitter.instruction("add x10, x10, #1");                                    // account for the nested parser
    scoped_owners::emit_store_unserialize_state(emitter, State::Active, "x10");

    emitter.label("__rt_unserialize_begin_reset");
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedMode);
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedList);
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedListMixed);
    wire_reference_state::emit_load(emitter, WireState::UnserializeLegacyActive, "x10");
    emitter.instruction("cbnz x10, __rt_unserialize_begin_keep_count");         // nested legacy payloads consume the enclosing reference indices
    reference_registry::emit_clear_count(emitter);
    emitter.label("__rt_unserialize_begin_keep_count");
    scoped_owners::emit_clear_unserialize_state(emitter, State::Depth);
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
    SNAPSHOT.emit_retire_current_owner(emitter, "__rt_unserialize_end_list_done");
    SNAPSHOT.emit_restore_or_jump(emitter);
    scoped_owners::emit_load_unserialize_state(emitter, State::Active, "x11");
    emitter.instruction("sub x11, x11, #1");                                    // account for the completed nested parser
    scoped_owners::emit_store_unserialize_state(emitter, State::Active, "x11");
    reference_snapshot::emit_release(emitter);
    emitter.instruction("b __rt_unserialize_end_return");                       // preserve the restored outer context

    emitter.label("__rt_unserialize_end_top");
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedMode);
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedListMixed);
    reference_registry::emit_clear_count(emitter);
    scoped_owners::emit_clear_unserialize_state(emitter, State::Depth);
    scoped_owners::emit_clear_unserialize_state(emitter, State::Active);
    scoped_owners::emit_clear_unserialize_state(emitter, State::Context);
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
    scoped_owners::emit_load_unserialize_state(emitter, State::Active, "r10");
    emitter.instruction("test r10, r10");                                       // is another parser already active?
    emitter.instruction("jnz __rt_unserialize_begin_nested_x");                 // snapshot the outer call before resetting globals
    emitter.instruction("mov r10, 1");                                          // mark the top-level parser active
    scoped_owners::emit_store_unserialize_state(emitter, State::Active, "r10");
    emitter.instruction("jmp __rt_unserialize_begin_reset_x");                  // initialize the fresh per-call state

    emitter.label("__rt_unserialize_begin_nested_x");
    emitter.instruction("cmp r10, 256");                                        // has reentrant parser nesting reached its hard limit?
    emitter.instruction("jae __rt_unser_depth_fatal_x");                        // reject another snapshot before allocating bounded heap state
    SNAPSHOT.emit_prepare_prefix(emitter, "__rt_unserialize_begin_copy_count_x");
    SNAPSHOT.emit_push(emitter);
    scoped_owners::emit_load_unserialize_state(emitter, State::Active, "r10");
    emitter.instruction("add r10, 1");                                          // account for the nested parser
    scoped_owners::emit_store_unserialize_state(emitter, State::Active, "r10");

    emitter.label("__rt_unserialize_begin_reset_x");
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedMode);
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedList);
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedListMixed);
    wire_reference_state::emit_load(emitter, WireState::UnserializeLegacyActive, "r10");
    emitter.instruction("cmp r10, 0");                                         // nested legacy payloads share reference numbering
    emitter.instruction("jne __rt_unserialize_begin_keep_count_x");             // preserve the enclosing live reference count
    reference_registry::emit_clear_count(emitter);
    emitter.label("__rt_unserialize_begin_keep_count_x");
    scoped_owners::emit_clear_unserialize_state(emitter, State::Depth);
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
    SNAPSHOT.emit_retire_current_owner(emitter, "__rt_unserialize_end_list_done_x");
    SNAPSHOT.emit_restore_or_jump(emitter);
    scoped_owners::emit_load_unserialize_state(emitter, State::Active, "r10");
    emitter.instruction("sub r10, 1");                                          // account for the completed nested parser
    scoped_owners::emit_store_unserialize_state(emitter, State::Active, "r10");
    reference_snapshot::emit_release(emitter);
    emitter.instruction("jmp __rt_unserialize_end_return_x");                   // preserve the restored outer context

    emitter.label("__rt_unserialize_end_top_x");
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedMode);
    scoped_owners::emit_clear_unserialize_state(emitter, State::AllowedListMixed);
    reference_registry::emit_clear_count(emitter);
    scoped_owners::emit_clear_unserialize_state(emitter, State::Depth);
    scoped_owners::emit_clear_unserialize_state(emitter, State::Active);
    scoped_owners::emit_clear_unserialize_state(emitter, State::Context);
    emitter.label("__rt_unserialize_end_return_x");
    crate::codegen_support::abi::load_at_offset(emitter, "rdi", 8);
    crate::codegen_support::abi::load_at_offset(emitter, "rsi", 24);
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_unserialize_finish_data");
    emitter.instruction("leave");                                               // restore the caller frame and stack
    emitter.instruction("ret");                                                 // return the unchanged parse result
}
