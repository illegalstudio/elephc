//! Purpose:
//! Emits the `__rt_gc_collect_cycles`, `__rt_gc_collect_cycles_done` runtime helper assembly for gc collect cycles.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - GC helpers must honor cycle-collection suppression, mark bits, and parent/child references without double-releasing values.

use crate::codegen_support::runtime::arrays::hash_layout;
use crate::codegen_support::emit::Emitter;
use super::gc_candidates::scans;
use crate::codegen_support::runtime::exceptions::deep_cleanup::Scope;

const CLEANUP: Scope = Scope { arm: 104, x86: 64 };
use crate::codegen_support::platform::Arch;
use crate::codegen_support::sentinels::{REFERENCE_CELL_HEAP_KIND, CALLABLE_HEAP_KIND};

use super::gc_collect_cycles_x86_64::emit_gc_collect_cycles_linux_x86_64;

/// Emits `__rt_gc_collect_cycles` and `__rt_gc_collect_cycles_done` runtime helpers.
///
/// Reclaims unreachable refcounted graphs after counting heap edges and marking external roots.
/// Dynamic-property hashes and boxed reference children participate in both traversals.
/// Destructors run while all captured graph storage is intact, then resumable cleanup
/// frees unreachable nodes and propagates a pending exception after restoring GC state.
/// Bit 17 records the original candidate set so destructor allocations survive this scan.
///
/// Input: `emitter` must be initialized for the target architecture.
/// Side effects: may invoke `__rt_gc_note_child_ref`, `__rt_gc_mark_reachable`, and
/// deep-free helpers; sets `_gc_collecting` flag for re-entry suppression.
///
/// On x86_64 Linux, delegates to the target-specific emitter.
pub fn emit_gc_collect_cycles(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_gc_collect_cycles_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: gc_collect_cycles ---");
    super::gc_host_roots::entry(emitter);
    emitter.label_global("__rt_gc_collect_cycles_explicit");
    super::gc_host_roots::begin(emitter);

    // -- avoid recursive re-entry while the collector is already running --
    emitter.instruction("mov x0, #0");                                          // a nested collection reports zero collected nodes
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_gc_collecting");
    emitter.instruction("ldr x10, [x9]");                                       // load the current collector-active flag
    emitter.instruction("cbnz x10, __rt_gc_collect_cycles_done");               // nested collection attempts are ignored

    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x10", "_gc_release_suppressed", 0);
    emitter.instruction("cbnz x10, __rt_gc_collect_cycles_done");               // defer root scans until enclosing container cleanup is complete
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_gc_collecting");
    emitter.instruction("mov x10, #1");                                         // guard nested collection before any PHP destructor can run
    emitter.instruction("str x10, [x9]");                                       // publish the active collector state on AArch64

    // -- set up a stack frame for the collector state --
    // Stack layout:
    //   [sp, #0]  = current heap header scan pointer
    //   [sp, #8]  = initial heap end
    //   [sp, #16] = heap base
    //   [sp, #24] = scratch / saved next header
    //   [sp, #48] = saved x19
    //   [sp, #56] = saved x20
    //   [sp, #64] = saved x29
    //   [sp, #72] = saved x30
    //   [sp, #80] = collected graph-node count
    //   [sp, #96] = destructor rescan state
    //   [sp, #104] = pending cleanup exception
    //   [sp, #112] = enclosing GC suppression
    emitter.instruction("sub sp, sp, #128");                                    // allocate collector stack frame
    emitter.instruction("str x19, [sp, #48]");                                  // preserve the callee-saved scratch register used during child scans
    emitter.instruction("str x20, [sp, #56]");                                  // preserve the callee-saved payload-size register used during heap scans
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // set up the collector frame pointer
    emitter.instruction("str xzr, [sp, #96]");                                  // start with no destructor-driven rescan
    CLEANUP.begin(emitter);
    emitter.instruction("bl __rt_gc_collector_begin");                          // start timing this complete collector pass

    // -- refresh heap bounds after destructor callbacks have mutated the graph --
    emitter.label("__rt_gc_collect_cycles_recount");
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_gc_prepare_candidates");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("str x9, [sp, #16]");                                   // save the heap base for later scans
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_heap_off");
    emitter.instruction("ldr x10, [x10]");                                      // load the current heap offset
    emitter.instruction("add x10, x9, x10");                                    // compute the current heap end
    scans::bounds(emitter, ("x9", "x10"), ("r8", "r9"), "collector");
    emitter.instruction("str x9, [sp, #16]");                                   // retain the selected scan beginning
    emitter.instruction("str x10, [sp, #8]");                                   // save the initial heap end for the metadata passes
    emitter.instruction("str x9, [sp, #0]");                                    // initialize the scan pointer to the heap base
    emitter.instruction("str xzr, [sp, #80]");                                  // initialize the collected graph-node count
    emitter.instruction("str xzr, [sp, #120]");                                 // initialize the collected object-cycle count

    // -- pass 1: clear all transient GC metadata while preserving kind + array value_type --
    emitter.label("__rt_gc_collect_cycles_clear_loop");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the current heap header scan pointer
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the initial heap end
    emitter.instruction("cmp x9, x10");                                         // reached the end of the bump region?
    emitter.instruction("b.ge __rt_gc_collect_cycles_count_init");              // move on once every live block has been reset
    scans::header(emitter, "x9", "r8", "clear", None);
    emitter.instruction("ldr w11, [x9]");                                       // load this block payload size from the heap header
    emitter.instruction("ldr w12, [x9, #4]");                                   // load this block refcount from the heap header
    emitter.instruction("cbz w12, __rt_gc_collect_cycles_clear_next");          // free-list blocks keep kind=0 and need no reset
    emit_skip_parked_block(emitter, "w12", "__rt_gc_collect_cycles_clear_next");
    emitter.instruction("ldr x13, [x9, #8]");                                   // load the full kind word with any stale GC metadata
    emitter.instruction("and x14, x13, #0xff");                                 // distinguish graph nodes from strings with persistent identity flags
    emitter.instruction("cmp x14, #2");                                         // raw buffers and strings never carry incoming graph edges
    emitter.instruction("b.lo __rt_gc_collect_cycles_clear_next");              // preserve their metadata for final native identity retirement
    emitter.instruction("mov x14, #0xffff");                                    // preserve kind and indexed element storage
    emitter.instruction("movk x14, #0x8006, lsl #16");                          // preserve destructor completion and snapshot pins while clearing marks
    emitter.instruction("and x13, x13, x14");                                   // clear the transient incoming-count and reachable bits
    emitter.instruction("orr x13, x13, #0x20000");                              // mark only this scan's original live blocks as collection candidates
    emitter.instruction("str x13, [x9, #8]");                                   // persist the reset kind word
    emitter.label("__rt_gc_collect_cycles_clear_next");
    emitter.instruction("add x9, x9, x11");                                     // advance by the payload size
    emitter.instruction("add x9, x9, #16");                                     // skip the uniform 16-byte heap header
    scans::next(emitter, "x9", "r8", "[sp]", "[rbp - 24]", "arm_advance_3");
    emitter.instruction("str x9, [sp, #0]");                                    // save the next heap header scan pointer
    emitter.instruction("b __rt_gc_collect_cycles_clear_loop");                 // continue clearing transient metadata

    // -- pass 2: count incoming heap edges for every live refcounted block --
    emitter.label("__rt_gc_collect_cycles_count_init");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the heap base
    emitter.instruction("str x9, [sp, #0]");                                    // restart the scan at the heap base
    emitter.label("__rt_gc_collect_cycles_count_loop");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the current heap header scan pointer
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the initial heap end
    emitter.instruction("cmp x9, x10");                                         // reached the end of the bump region?
    emitter.instruction("b.ge __rt_gc_collect_cycles_root_init");               // move on once every live block has been scanned
    scans::header(emitter, "x9", "r8", "count", None);
    emitter.instruction("ldr w20, [x9]");                                       // load this block payload size from the heap header
    emitter.instruction("add x12, x9, #16");                                    // compute the user pointer for this heap block
    emitter.instruction("ldr w13, [x9, #4]");                                   // load this block refcount from the heap header
    emitter.instruction("cbz w13, __rt_gc_collect_cycles_count_next");          // free blocks contribute no outgoing graph edges
    emit_skip_parked_block(emitter, "w13", "__rt_gc_collect_cycles_count_next");
    emitter.instruction("ldr x14, [x9, #8]");                                   // load the full kind word for this heap block
    emitter.instruction("and x15, x14, #0xff");                                 // isolate the low-byte heap kind tag
    emitter.instruction("cmp x15, #2");                                         // is this at least an indexed array?
    emitter.instruction("b.lo __rt_gc_collect_cycles_count_next");              // strings/raw blocks contribute no outgoing cycle edges
    emitter.instruction("cmp x15, #5");                                         // is this within the array/hash/object/mixed range?
    emitter.instruction("b.ls __rt_gc_collect_cycles_count_known");             // accept the existing container kind range
    emitter.instruction(&format!("cmp x15, #{CALLABLE_HEAP_KIND}"));            // callable descriptors own graph captures
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_callable");          // select callable traversal or ownership dispatch
    emitter.instruction(&format!("cmp x15, #{REFERENCE_CELL_HEAP_KIND}"));      // also trace independently owned reference cells
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_reference");         // count the cell's typed payload edge
    emitter.instruction("b __rt_gc_collect_cycles_count_next");                 // ignore non-graph heap kinds
    emitter.label("__rt_gc_collect_cycles_count_known");
    emitter.instruction("cmp x15, #2");                                         // is this an indexed array?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_array");             // scan array payload children
    emitter.instruction("cmp x15, #3");                                         // is this an associative array / hash?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_hash");              // scan hash payload children
    emitter.instruction("cmp x15, #5");                                         // is this a boxed mixed cell?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_mixed");             // scan the boxed mixed child pointer
    emitter.instruction("b __rt_gc_collect_cycles_count_unreachable_object");   // remaining refcounted kind 4 is an object
    emitter.label("__rt_gc_collect_cycles_count_callable");
    emitter.instruction("add x0, x9, #16");                                     // pass the current descriptor payload, keeping the header cursor saved
    emitter.instruction("mov x1, #0");                                          // ARM counts every actual child in its transient header
    emitter.instruction("mov x2, #0");                                          // select incoming-edge accounting without reachability changes
    emitter.instruction("bl __rt_gc_callable_children");                        // include all typed native capture owners in the graph
    emitter.instruction("b __rt_gc_collect_cycles_count_next");                 // restore the stable source cursor before advancing
    emitter.label("__rt_gc_collect_cycles_count_reference");
    emitter.instruction("ubfx x15, x14, #8, #7");                               // read the cell payload descriptor from its header
    emitter.instruction("cmp x15, #4");                                         // scalar and string values cannot own a cyclic graph edge
    emitter.instruction("b.lo __rt_gc_collect_cycles_count_next");              // skip non-graph cell payloads
    emitter.instruction("cmp x15, #10");                                        // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_collect_cycles_callable_tag_153");        // admit callable ownership without admitting scalar tags
    emitter.instruction("cmp x15, #7");                                         // only container and boxed payloads are collector nodes
    emitter.instruction("b.hi __rt_gc_collect_cycles_count_next");              // ignore resource and callable scalar descriptors
    emitter.label("__rt_gc_collect_cycles_callable_tag_153");
    emitter.instruction("ldr x0, [x12]");                                       // load the reference cell's contained graph child
    emitter.instruction("bl __rt_gc_note_child_ref");                           // account for the cell's single payload ownership
    emitter.instruction("b __rt_gc_collect_cycles_count_next");                 // continue with the next heap node

    emitter.label("__rt_gc_collect_cycles_count_array");
    emitter.instruction("lsr x15, x14, #8");                                    // move the packed array value_type tag into the low bits
    emitter.instruction("and x15, x15, #0x7f");                                 // isolate the packed array value_type tag without the persistent COW flag
    emitter.instruction("cmp x15, #4");                                         // is this an array-of-arrays payload?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_array_setup");       // scan nested array child pointers
    emitter.instruction("cmp x15, #5");                                         // is this an array-of-hashes payload?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_array_setup");       // scan nested hash child pointers
    emitter.instruction("cmp x15, #6");                                         // is this an array-of-objects payload?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_array_setup");       // scan nested object child pointers
    emitter.instruction("cmp x15, #10");                                        // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_collect_cycles_callable_tag_168");        // admit callable ownership without admitting scalar tags
    emitter.instruction("cmp x15, #7");                                         // is this an array-of-mixed payload?
    emitter.instruction("b.ne __rt_gc_collect_cycles_count_next");              // scalar/string arrays contribute no refcounted edges
    emitter.label("__rt_gc_collect_cycles_callable_tag_168");
    emitter.label("__rt_gc_collect_cycles_count_array_setup");
    emitter.instruction("ldr x13, [x12]");                                      // load the array length
    emitter.instruction("str x13, [sp, #24]");                                  // save the array length for the loop bound
    emitter.instruction("mov x13, #0");                                         // initialize the array index to zero
    emitter.label("__rt_gc_collect_cycles_count_array_loop");
    emitter.instruction("ldr x14, [sp, #24]");                                  // reload the array length
    emitter.instruction("cmp x13, x14");                                        // have we visited every array element?
    emitter.instruction("b.ge __rt_gc_collect_cycles_count_next");              // finish the array scan once all elements were visited
    emitter.instruction("lsl x15, x13, #3");                                    // compute the byte offset for an 8-byte child slot
    emitter.instruction("add x15, x15, #24");                                   // skip the 24-byte array header
    emitter.instruction("ldr x0, [x12, x15]");                                  // load the nested child pointer from the array slot
    emitter.instruction("str x12, [sp, #32]");                                  // preserve the parent array pointer across the helper call
    emitter.instruction("str x13, [sp, #40]");                                  // preserve the array index across the helper call
    emitter.instruction("bl __rt_gc_note_child_ref");                           // add one incoming heap edge to the nested child
    emitter.instruction("ldr x12, [sp, #32]");                                  // restore the parent array pointer after the helper call
    emitter.instruction("ldr x13, [sp, #40]");                                  // restore the array index after the helper call
    emitter.instruction("add x13, x13, #1");                                    // advance to the next array element
    emitter.instruction("b __rt_gc_collect_cycles_count_array_loop");           // continue scanning array child pointers

    emitter.label("__rt_gc_collect_cycles_count_hash");
    emitter.instruction("ldr x13, [x12, #8]");                                  // load the hash capacity
    emitter.instruction("mov x14, #0");                                         // initialize the slot index to zero
    emitter.label("__rt_gc_collect_cycles_count_hash_loop");
    emitter.instruction("cmp x14, x13");                                        // have we visited every hash slot?
    emitter.instruction("b.ge __rt_gc_collect_cycles_count_next");              // finish the hash scan once all slots were visited
    emitter.instruction("mov x15, #64");                                        // each hash entry occupies 64 bytes with per-entry tags and insertion-order links
    hash_layout::emit_entry_address(emitter, "x15", "x12", "x14");
    emitter.instruction("ldr x0, [x15]");                                       // load the occupied flag from this slot
    emitter.instruction("cmp x0, #1");                                          // is this hash slot occupied?
    emitter.instruction("b.ne __rt_gc_collect_cycles_count_hash_next");         // skip empty or tombstone slots
    emitter.instruction("ldr x0, [x15, #40]");                                  // load this entry's runtime value_tag
    emitter.instruction("cmp x0, #4");                                          // does this entry hold a heap-backed child?
    emitter.instruction("b.lo __rt_gc_collect_cycles_count_hash_next");         // scalar/string entries contribute no graph edges
    emitter.instruction("cmp x0, #11");                                         // is this entry a member of a PHP reference set?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_hash_child");        // managed reference cells are ordinary graph edges
    emitter.instruction("cmp x0, #10");                                         // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_collect_cycles_callable_tag_205");        // admit callable ownership without admitting scalar tags
    emitter.instruction("cmp x0, #7");                                          // do the per-entry heap-backed tags stay within range?
    emitter.instruction("b.hi __rt_gc_collect_cycles_count_hash_next");         // unknown per-entry tags are ignored
    emitter.label("__rt_gc_collect_cycles_callable_tag_205");
    emitter.label("__rt_gc_collect_cycles_count_hash_child");
    emitter.instruction("ldr x0, [x15, #24]");                                  // load the nested child pointer from the hash value
    emitter.instruction("str x12, [sp, #32]");                                  // preserve the parent hash pointer across the helper call
    emitter.instruction("str x13, [sp, #40]");                                  // preserve the hash capacity across the helper call
    emitter.instruction("str x14, [sp, #24]");                                  // preserve the slot index across the helper call
    emitter.instruction("bl __rt_gc_note_child_ref");                           // add one incoming heap edge to the nested child
    emitter.instruction("ldr x12, [sp, #32]");                                  // restore the parent hash pointer after the helper call
    emitter.instruction("ldr x13, [sp, #40]");                                  // restore the hash capacity after the helper call
    emitter.instruction("ldr x14, [sp, #24]");                                  // restore the slot index after the helper call
    emitter.label("__rt_gc_collect_cycles_count_hash_next");
    emitter.instruction("add x14, x14, #1");                                    // advance to the next hash slot
    emitter.instruction("b __rt_gc_collect_cycles_count_hash_loop");            // continue scanning hash child pointers

    emitter.label("__rt_gc_collect_cycles_count_mixed");
    emitter.instruction("ldr x15, [x12]");                                      // load the boxed mixed runtime value_tag
    emitter.instruction("cmp x15, #4");                                         // does the boxed mixed value hold a heap-backed child?
    emitter.instruction("b.lo __rt_gc_collect_cycles_count_next");              // scalar/string/null mixed payloads contribute no graph edges
    emitter.instruction("cmp x15, #10");                                        // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_collect_cycles_callable_tag_224");        // admit callable ownership without admitting scalar tags
    emitter.instruction("cmp x15, #7");                                         // do boxed mixed tags stay within the supported heap-backed range?
    emitter.instruction("b.hi __rt_gc_collect_cycles_count_next");              // unknown mixed tags are ignored
    emitter.label("__rt_gc_collect_cycles_callable_tag_224");
    emitter.instruction("ldr x0, [x12, #8]");                                   // load the boxed mixed child pointer
    emitter.instruction("bl __rt_gc_note_child_ref");                           // add one incoming heap edge to the boxed child
    emitter.instruction("b __rt_gc_collect_cycles_count_next");                 // mixed-child counting is complete

    emitter.label("__rt_gc_collect_cycles_count_unreachable_object");
    emitter.instruction("mov x0, x12");                                         // pass the owning object to the optional eval-edge walker
    emitter.instruction("mov x1, xzr");                                         // ARM64 counts every edge directly in the child header
    emitter.instruction("mov x2, xzr");                                         // select incoming-edge counting rather than marking
    emitter.instruction("bl __rt_gc_object_children");                          // include retained closure receivers in heap graph accounting
    emitter.instruction("ldr x12, [sp]");                                       // recover the current heap header after callback clobbers
    scans::header(emitter, "x12", "rdx", "count_object_restore", None);
    emitter.instruction("add x12, x12, #16");                                   // restore the source object payload pointer
    emitter.instruction("ldr x14, [x12]");                                      // load the runtime class_id from the object payload
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_class_gc_desc_count");
    emitter.instruction("ldr x15, [x15]");                                      // load the number of emitted class descriptors
    emitter.instruction("cmp x14, x15");                                        // is the class_id within range?
    emitter.instruction("b.hs __rt_gc_collect_cycles_count_next");              // invalid class ids contribute no traversable edges
    emitter.instruction("lsl x10, x14, #3");                                    // scale the class id by eight bytes for class-layout tables
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_class_object_payload_sizes");
    emitter.instruction("ldr x13, [x15, x10]");                                 // load the class-declared payload size, not reused heap capacity
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_class_object_dynamic_prop_flags");
    emitter.instruction("ldr x15, [x15, x10]");                                 // load whether the layout includes a dynamic-property tail
    emitter.instruction("sub x13, x13, #8");                                    // subtract the leading class_id field
    emitter.instruction("sub x13, x13, x15, lsl #3");                           // exclude the optional eight-byte dynamic-property tail
    emitter.instruction("lsr x13, x13, #4");                                    // divide the fixed property region by 16 bytes per slot
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_class_gc_desc_ptrs");
    emitter.instruction("lsl x14, x14, #3");                                    // scale class_id by 8 bytes per descriptor pointer
    emitter.instruction("ldr x14, [x15, x14]");                                 // load the property-tag descriptor pointer
    emitter.instruction("mov x15, #0");                                         // initialize the property index to zero
    emitter.label("__rt_gc_collect_cycles_count_object_loop");
    emitter.instruction("cmp x15, x13");                                        // have we visited every property slot?
    emitter.instruction("b.ge __rt_gc_collect_cycles_count_object_dynamic");    // inspect the dynamic-property hash after fixed slots
    emitter.instruction("mov x0, #16");                                         // each property slot occupies 16 bytes
    emitter.instruction("mul x0, x15, x0");                                     // compute the byte offset for this property slot
    emitter.instruction("add x0, x0, #8");                                      // skip the leading class_id field
    emitter.instruction("ldrb w10, [x14, x15]");                                // load the compile-time property tag for this slot
    emitter.instruction("cmp x10, #11");                                        // owned property references point to independent graph nodes
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_object_child");      // count the object-to-cell ownership edge
    emitter.instruction("cmp x10, #4");                                         // is this a compile-time indexed-array property?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_object_child");      // count nested array property pointers
    emitter.instruction("cmp x10, #5");                                         // is this a compile-time associative-array property?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_object_child");      // count nested hash property pointers
    emitter.instruction("cmp x10, #6");                                         // is this a compile-time object property?
    emitter.instruction("b.eq __rt_gc_collect_cycles_count_object_child");      // count compile-time object property pointers
    emitter.instruction("cmp x10, #10");                                        // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_collect_cycles_callable_tag_269");        // admit callable ownership without admitting scalar tags
    emitter.instruction("cmp x10, #7");                                         // is this a compile-time mixed property?
    emitter.instruction("b.ne __rt_gc_collect_cycles_count_object_next");       // scalar and string properties contribute no refcounted edges
    emitter.label("__rt_gc_collect_cycles_callable_tag_269");
    // Mixed properties own a boxed cell; its visitor inspects the runtime payload tag.
    emitter.label("__rt_gc_collect_cycles_count_object_child");
    emitter.instruction("ldr x0, [x12, x0]");                                   // load the nested child pointer from the property slot
    emitter.instruction("str x12, [sp, #32]");                                  // preserve the parent object pointer across the helper call
    emitter.instruction("str x13, [sp, #40]");                                  // preserve the property count across the helper call
    emitter.instruction("str x14, [sp, #24]");                                  // preserve the descriptor pointer across the helper call
    emitter.instruction("mov x19, x15");                                        // preserve the property index in a callee-saved register
    emitter.instruction("bl __rt_gc_note_child_ref");                           // add one incoming heap edge to the nested child
    emitter.instruction("ldr x12, [sp, #32]");                                  // restore the parent object pointer after the helper call
    emitter.instruction("ldr x13, [sp, #40]");                                  // restore the property count after the helper call
    emitter.instruction("ldr x14, [sp, #24]");                                  // restore the descriptor pointer after the helper call
    emitter.instruction("mov x15, x19");                                        // restore the property index after the helper call
    emitter.label("__rt_gc_collect_cycles_count_object_next");
    emitter.instruction("add x15, x15, #1");                                    // advance to the next property slot
    emitter.instruction("b __rt_gc_collect_cycles_count_object_loop");          // continue scanning object child pointers

    // -- dynamic-property storage is an owned graph edge, including stdClass --
    emitter.label("__rt_gc_collect_cycles_count_object_dynamic");
    emitter.instruction("ldr x12, [sp, #0]");                                   // reload the source heap header after fixed-slot traversal
    scans::header(emitter, "x12", "rdx", "count_dynamic_restore", None);
    emitter.instruction("add x12, x12, #16");                                   // recover the object payload pointer
    emitter.instruction("ldr x14, [x12]");                                      // read the already-validated runtime class id
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_class_object_dynamic_prop_flags");
    emitter.instruction("ldr x15, [x15, x14, lsl #3]");                         // determine whether this object owns a dynamic-property hash
    emitter.instruction("cbz x15, __rt_gc_collect_cycles_count_next");          // fixed-only objects have no extra graph edge
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_class_object_payload_sizes");
    emitter.instruction("ldr x15, [x15, x14, lsl #3]");                         // locate the tail using the declared layout size
    emitter.instruction("sub x15, x15, #8");                                    // the hash occupies the final payload word
    emitter.instruction("ldr x0, [x12, x15]");                                  // load the dynamic-property hash child
    emitter.instruction("bl __rt_gc_note_child_ref");                           // count the object's ownership of its dynamic properties

    emitter.label("__rt_gc_collect_cycles_count_next");
    emitter.instruction("ldr x9, [sp, #0]");                                    // restore the current heap header scan pointer after nested helper calls
    scans::header(emitter, "x9", "rdx", "count_next", None);
    emitter.instruction("add x9, x9, x20");                                     // advance by this block payload size
    emitter.instruction("add x9, x9, #16");                                     // skip the uniform 16-byte heap header
    scans::next(emitter, "x9", "r8", "[sp]", "[rbp - 24]", "arm_advance_2");
    emitter.instruction("str x9, [sp, #0]");                                    // save the next heap header scan pointer
    emitter.instruction("b __rt_gc_collect_cycles_count_loop");                 // continue counting incoming heap edges

    // -- pass 3: mark every block with external refs as a root, then recurse through its children --
    emitter.label("__rt_gc_collect_cycles_root_init");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the heap base
    emitter.instruction("str x9, [sp, #0]");                                    // restart the scan at the heap base
    emitter.label("__rt_gc_collect_cycles_root_loop");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the current heap header scan pointer
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the initial heap end
    emitter.instruction("cmp x9, x10");                                         // reached the end of the bump region?
    emitter.instruction("b.ge __rt_gc_collect_cycles_free_init");               // move on once every root candidate has been checked
    scans::header(emitter, "x9", "r8", "root", None);
    emitter.instruction("ldr w11, [x9]");                                       // load this block payload size from the heap header
    emitter.instruction("ldr w12, [x9, #4]");                                   // load this block refcount from the heap header
    emitter.instruction("cbz w12, __rt_gc_collect_cycles_root_next");           // free blocks are not GC roots
    emit_skip_parked_block(emitter, "w12", "__rt_gc_collect_cycles_root_next");
    emitter.instruction("ldr x13, [x9, #8]");                                   // load the full kind word with incoming-edge counts
    emitter.instruction("and x14, x13, #0xff");                                 // isolate the low-byte heap kind tag
    emitter.instruction("cmp x14, #2");                                         // is this at least an indexed array?
    emitter.instruction("b.lo __rt_gc_collect_cycles_root_next");               // strings/raw blocks are outside the cycle collector set
    emitter.instruction("cmp x14, #5");                                         // is this within the array/hash/object/mixed range?
    emitter.instruction("b.ls __rt_gc_collect_cycles_root_known");              // accept existing container candidates
    emitter.instruction(&format!("cmp x14, #{CALLABLE_HEAP_KIND}"));            // callable descriptors own graph captures
    emitter.instruction("b.eq __rt_gc_collect_cycles_root_refcounted");         // select callable traversal or ownership dispatch
    emitter.instruction(&format!("cmp x14, #{REFERENCE_CELL_HEAP_KIND}"));      // owned reference cells can have external local aliases
    emitter.instruction("b.eq __rt_gc_collect_cycles_root_refcounted");         // compare cell owners against incoming object edges
    emitter.instruction("b __rt_gc_collect_cycles_root_next");                  // skip non-graph heap kinds
    emitter.label("__rt_gc_collect_cycles_root_known");
    emitter.instruction("cmp x14, #2");                                         // is this an indexed array candidate?
    emitter.instruction("b.ne __rt_gc_collect_cycles_root_refcounted");         // hashes/objects decide in their dedicated branches
    emitter.instruction("lsr x15, x13, #8");                                    // move the packed array value_type tag into the low bits
    emitter.instruction("and x15, x15, #0x7f");                                 // isolate the packed array value_type tag without the persistent COW flag
    emitter.instruction("cmp x15, #4");                                         // is this an array of indexed arrays?
    emitter.instruction("b.eq __rt_gc_collect_cycles_root_refcounted");         // refcounted array payloads participate in cycle collection
    emitter.instruction("cmp x15, #5");                                         // is this an array of associative arrays?
    emitter.instruction("b.eq __rt_gc_collect_cycles_root_refcounted");         // refcounted array payloads participate in cycle collection
    emitter.instruction("cmp x15, #6");                                         // is this an array of objects?
    emitter.instruction("b.eq __rt_gc_collect_cycles_root_refcounted");         // refcounted array payloads participate in cycle collection
    emitter.instruction("cmp x15, #10");                                        // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_collect_cycles_callable_tag_345");        // admit callable ownership without admitting scalar tags
    emitter.instruction("cmp x15, #7");                                         // is this an array of mixed boxes?
    emitter.instruction("b.ne __rt_gc_collect_cycles_root_next");               // scalar/string arrays are never cycle-collector candidates
    emitter.label("__rt_gc_collect_cycles_callable_tag_345");
    emitter.label("__rt_gc_collect_cycles_root_refcounted");
    emitter.instruction("ubfx x15, x13, #18, #1");                              // inspect the artificial snapshot owner marker
    emitter.instruction("sub w12, w12, w15");                                   // pins are not external PHP roots
    super::gc_host_roots::subtract_wrapper(emitter);
    emitter.instruction("uxtw x12, w12");                                       // widen the 32-bit refcount for comparison
    emitter.instruction("lsr x13, x13, #32");                                   // move the incoming heap-edge count into the low bits
    emitter.instruction("cmp x12, x13");                                        // does this block keep at least one external reference?
    emitter.instruction("b.ls __rt_gc_collect_cycles_root_next");               // refcount <= incoming means no external roots here
    emitter.instruction("add x0, x9, #16");                                     // convert the heap header address back to the user pointer
    emitter.instruction("str x9, [sp, #32]");                                   // preserve the current heap header scan pointer across recursive marking
    emitter.instruction("str x11, [sp, #24]");                                  // preserve the payload size across the recursive mark
    emitter.instruction("bl __rt_gc_mark_reachable");                           // recursively mark this externally-rooted graph reachable
    emitter.instruction("ldr x9, [sp, #32]");                                   // restore the current heap header scan pointer after the mark recursion
    emitter.instruction("ldr x11, [sp, #24]");                                  // restore the payload size after the mark recursion
    emitter.label("__rt_gc_collect_cycles_root_next");
    emitter.instruction("add x9, x9, x11");                                     // advance by this block payload size
    emitter.instruction("add x9, x9, #16");                                     // skip the uniform 16-byte heap header
    scans::next(emitter, "x9", "r8", "[sp]", "[rbp - 24]", "arm_advance_1");
    emitter.instruction("str x9, [sp, #0]");                                    // save the next heap header scan pointer
    emitter.instruction("b __rt_gc_collect_cycles_root_loop");                  // continue looking for externally-rooted nodes

    // -- run protected destructors and recount, then sweep the final unreachable graph --
    emitter.label("__rt_gc_collect_cycles_free_init");
    super::gc_host_roots::publish(emitter);
    emitter.instruction("bl __rt_gc_destructors");                              // protect candidate data and run destructors before reclamation
    emitter.instruction("cbnz x0, __rt_gc_collect_cycles_recount");             // observe mutations and resurrection before choosing doomed nodes
    emitter.instruction("bl __rt_gc_weak_observers");                           // retire weak keys while candidate snapshots still protect callbacks
    emitter.instruction("cbnz x0, __rt_gc_collect_cycles_recount");             // mark callback mutations and new allocations before sweeping
    emitter.instruction("bl __rt_gc_unpin_reachable");                          // surviving nodes keep only their real PHP owners
    emitter.instruction("bl __rt_gc_free_begin");                               // start timing graph reclamation separately
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_gc_freeing_unreachable");
    emitter.instruction("mov x10, #1");                                         // suppress nested decrements of doomed graph children during sweep
    emitter.instruction("str x10, [x9]");                                       // keep sweep-only suppression separate from collector reentry
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the heap base
    emitter.instruction("str x9, [sp, #0]");                                    // restart the free scan at the heap base
    emitter.label("__rt_gc_collect_cycles_free_loop");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the current heap header scan pointer
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the heap base for the dynamic end calculation
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_heap_off");
    emitter.instruction("ldr x11, [x11]");                                      // load the current heap offset after any tail trimming
    emitter.instruction("add x10, x10, x11");                                   // compute the current heap end after collection frees
    scans::bounds(emitter, ("x16", "x10"), ("r8", "r9"), "arm_free");
    emitter.instruction("cmp x9, x10");                                         // reached the end of the current bump region?
    emitter.instruction("b.ge __rt_gc_collect_cycles_finish");                  // finish once every surviving header was scanned
    scans::header(emitter, "x9", "r8", "free", Some("__rt_gc_collect_cycles_free_next"));
    emitter.instruction("ldr w11, [x9]");                                       // load this block payload size from the heap header
    emitter.instruction("ldr w12, [x9, #4]");                                   // load this block refcount from the heap header
    emitter.instruction("cbz w12, __rt_gc_collect_cycles_free_next");           // free-list blocks are already reclaimed
    emit_skip_parked_block(emitter, "w12", "__rt_gc_collect_cycles_free_next");
    emitter.instruction("ldr x13, [x9, #8]");                                   // load the full kind word with reachable marks
    emitter.instruction("and x14, x13, #0xff");                                 // isolate the low-byte heap kind tag
    emitter.instruction("cmp x14, #2");                                         // is this at least an indexed array?
    emitter.instruction("b.lo __rt_gc_collect_cycles_free_next");               // strings/raw blocks are outside the cycle collector set
    emitter.instruction("cmp x14, #5");                                         // is this within the array/hash/object/mixed range?
    emitter.instruction("b.ls __rt_gc_collect_cycles_free_known");              // accept existing container candidates
    emitter.instruction(&format!("cmp x14, #{CALLABLE_HEAP_KIND}"));            // callable descriptors own graph captures
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_refcounted");         // select callable traversal or ownership dispatch
    emitter.instruction(&format!("cmp x14, #{REFERENCE_CELL_HEAP_KIND}"));      // owned reference cells are swept independently
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_refcounted");         // apply reachability to the cell node
    emitter.instruction("b __rt_gc_collect_cycles_free_next");                  // skip non-graph heap kinds
    emitter.label("__rt_gc_collect_cycles_free_known");
    emitter.instruction("cmp x14, #2");                                         // is this an indexed array candidate?
    emitter.instruction("b.ne __rt_gc_collect_cycles_free_refcounted");         // hashes/objects decide in their dedicated branches
    emitter.instruction("lsr x15, x13, #8");                                    // move the packed array value_type tag into the low bits
    emitter.instruction("and x15, x15, #0x7f");                                 // isolate the packed array value_type tag without the persistent COW flag
    emitter.instruction("cmp x15, #4");                                         // is this an array of indexed arrays?
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_refcounted");         // refcounted array payloads participate in cycle collection
    emitter.instruction("cmp x15, #5");                                         // is this an array of associative arrays?
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_refcounted");         // refcounted array payloads participate in cycle collection
    emitter.instruction("cmp x15, #6");                                         // is this an array of objects?
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_refcounted");         // refcounted array payloads participate in cycle collection
    emitter.instruction("cmp x15, #10");                                        // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_collect_cycles_callable_tag_415");        // admit callable ownership without admitting scalar tags
    emitter.instruction("cmp x15, #7");                                         // is this an array of mixed boxes?
    emitter.instruction("b.ne __rt_gc_collect_cycles_free_next");               // scalar/string arrays are never cycle-collector candidates
    emitter.label("__rt_gc_collect_cycles_callable_tag_415");
    emitter.label("__rt_gc_collect_cycles_free_refcounted");
    emitter.instruction("mov x15, #1");                                         // prepare the reachable-bit mask
    emitter.instruction("lsl x15, x15, #16");                                   // x15 = GC reachable bit in the kind word
    emitter.instruction("tst x13, x15");                                        // did the root-mark pass keep this block reachable?
    emitter.instruction("b.ne __rt_gc_collect_cycles_free_next");               // reachable blocks stay alive
    emitter.instruction("ldr x10, [sp, #80]");                                  // load the number of graph nodes selected so far
    emitter.instruction("add x10, x10, #1");                                    // count this unreachable graph node
    emitter.instruction("str x10, [sp, #80]");                                  // persist the updated collection result
    emitter.instruction("cmp x14, #4");                                         // is this unreachable node a PHP object?
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_object_count");       // count object cycles separately from their array payloads
    emitter.instruction("cmp x14, #6");                                         // is this unreachable node a throwable object?
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_object_count");       // throwables participate in object cycles
    emitter.instruction(&format!("cmp x14, #{CALLABLE_HEAP_KIND}"));            // is this unreachable node a callable descriptor?
    emitter.instruction("b.ne __rt_gc_collect_cycles_free_object_count_done");  // array and mixed payloads do not add an object cycle
    emitter.label("__rt_gc_collect_cycles_free_object_count");
    emitter.instruction("ldr x10, [sp, #120]");                                 // load the object-cycle count
    emitter.instruction("add x10, x10, #1");                                    // count this unreachable object graph node
    emitter.instruction("str x10, [sp, #120]");                                 // persist the object-cycle count
    emitter.label("__rt_gc_collect_cycles_free_object_count_done");
    emitter.instruction("add x10, x9, x11");                                    // compute the next header before reclaiming this block
    emitter.instruction("add x10, x10, #16");                                   // account for the 16-byte heap header
    scans::next(emitter, "x10", "r10", "[sp]", "[rbp - 24]", "arm_sweep");
    emitter.instruction("str x10, [sp, #0]");                                   // save the next header before deep-freeing this block
    emitter.instruction("ldr w10, [x9, #4]");                                   // retain the guard left by the earlier object destructor phase
    emitter.instruction("and w10, w10, #0x80000000");                           // clear ordinary owners while preserving destruction-in-progress
    emitter.instruction("str w10, [x9, #4]");                                   // prevent back-edge reentry without running the destructor twice
    emitter.instruction("add x0, x9, #16");                                     // convert the heap header back to the user pointer
    emitter.instruction("cmp x14, #2");                                         // is this an indexed array?
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_array");              // deep-free unreachable arrays
    emitter.instruction("cmp x14, #3");                                         // is this an associative array / hash?
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_hash");               // deep-free unreachable hashes
    emitter.instruction("cmp x14, #5");                                         // is this a boxed mixed cell?
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_mixed");              // deep-free unreachable mixed cells
    emitter.instruction(&format!("cmp x14, #{CALLABLE_HEAP_KIND}"));            // callable descriptors own graph captures
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_callable");           // select callable traversal or ownership dispatch
    emitter.instruction(&format!("cmp x14, #{REFERENCE_CELL_HEAP_KIND}"));      // distinguish cell nodes from ordinary object storage
    emitter.instruction("b.eq __rt_gc_collect_cycles_free_reference");          // retire an unreachable cell with its typed payload
    emitter.instruction("bl __rt_object_free_deep");                            // deep-free unreachable objects
    emitter.instruction("b __rt_gc_collect_cycles_free_loop");                  // continue scanning from the saved next header
    emitter.label("__rt_gc_collect_cycles_free_array");
    CLEANUP.call(emitter, "__rt_array_free_deep", false);                             // deep-free the unreachable array graph node
    emitter.instruction("b __rt_gc_collect_cycles_free_loop");                  // continue scanning from the saved next header
    emitter.label("__rt_gc_collect_cycles_free_hash");
    CLEANUP.call(emitter, "__rt_hash_free_deep", false);                              // deep-free the unreachable hash graph node
    emitter.instruction("b __rt_gc_collect_cycles_free_loop");                  // continue scanning from the saved next header
    emitter.label("__rt_gc_collect_cycles_free_mixed");
    emitter.instruction("bl __rt_mixed_free_deep");                             // deep-free the unreachable mixed graph node
    emitter.instruction("b __rt_gc_collect_cycles_free_loop");                  // resume after releasing the Mixed node
    emitter.label("__rt_gc_collect_cycles_free_callable");
    CLEANUP.call(emitter, "__rt_callable_descriptor_free_deep", false); // retire doomed captures through protected final-owner cleanup
    emitter.instruction("b __rt_gc_collect_cycles_free_loop");                  // resume the stable heap or candidate-vector scan
    emitter.label("__rt_gc_collect_cycles_free_reference");
    emitter.instruction("bl __rt_reference_cell_free_deep");                    // free the unreachable reference cell without revisiting doomed children
    emitter.instruction("b __rt_gc_collect_cycles_free_loop");                  // continue scanning from the saved next header
    emitter.label("__rt_gc_collect_cycles_free_next");
    emitter.instruction("add x9, x9, x11");                                     // advance by this block payload size
    emitter.instruction("add x9, x9, #16");                                     // skip the uniform 16-byte heap header
    scans::next(emitter, "x9", "r8", "[sp]", "[rbp - 24]", "arm_advance_0");
    emitter.instruction("str x9, [sp, #0]");                                    // save the next heap header scan pointer
    emitter.instruction("b __rt_gc_collect_cycles_free_loop");                  // continue scanning for unreachable graph nodes

    emitter.label("__rt_gc_collect_cycles_finish");
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_gc_finish_candidates");
    emitter.instruction("bl __rt_gc_drop_pins");                                // dispose snapshots without touching already reclaimed PHP nodes
    crate::codegen_support::abi::emit_store_zero_to_symbol(emitter, "_gc_freeing_unreachable", 0);
    emitter.instruction("bl __rt_gc_collector_end");                            // accumulate collector and graph-free phase durations
    emitter.instruction("ldr x0, [sp, #80]");                                   // return the number of unreachable graph nodes reclaimed
    emitter.instruction("cbz x0, __rt_gc_collect_cycles_stats_done");           // empty passes do not count as productive collector runs
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_gc_runs");
    emitter.instruction("ldr x10, [x9]");                                       // load productive collector runs
    emitter.instruction("add x10, x10, #1");                                    // include this productive pass
    emitter.instruction("str x10, [x9]");                                       // persist productive collector runs
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_gc_collected");
    emitter.instruction("ldr x10, [x9]");                                       // load the cumulative collected-node count
    emitter.instruction("add x10, x10, x0");                                    // include the nodes reclaimed by this pass
    emitter.instruction("str x10, [x9]");                                       // persist the cumulative collected-node count
    emitter.label("__rt_gc_collect_cycles_stats_done");
    super::gc_host_roots::finish(emitter);
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_gc_collecting");
    emitter.instruction("str xzr, [x9]");                                       // mark the collector as inactive again
    CLEANUP.finish(emitter);
    emitter.instruction("cbz x0, __rt_gc_collect_cycles_cleanup_done");         // preserve a cleanup throw until the collector frame is gone
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x0", "_exc_value", 0);
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x1", "_gc_pending_throw", 0);
    crate::codegen_support::abi::emit_store_reg_to_symbol(emitter, "x0", "_gc_pending_throw", 0);
    crate::codegen_support::abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    emitter.instruction("bl __rt_exception_chain");                             // keep an earlier destructor throw behind the cleanup throw
    emitter.label("__rt_gc_collect_cycles_cleanup_done");
    emitter.instruction("ldr x0, [sp, #80]");                                   // load the reclaimed-node count
    emitter.instruction("ldr x1, [sp, #120]");                                  // load the object-cycle count
    emitter.instruction("cbz x1, __rt_gc_collect_cycles_use_node_count");       // array-only graphs keep their node count
    emitter.instruction("mov x0, x1");                                          // PHP reports object cycles, not their array payload nodes
    emitter.label("__rt_gc_collect_cycles_use_node_count");
    emitter.instruction("ldr x19, [sp, #48]");                                  // restore the callee-saved scratch register after collection
    emitter.instruction("ldr x20, [sp, #56]");                                  // restore the callee-saved payload-size register after collection
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // tear down the collector stack frame
    emitter.instruction("b __rt_gc_rethrow_pending");                           // propagate captured throws only after all collector state is balanced

    emitter.label("__rt_gc_collect_cycles_done");
    super::gc_host_roots::finish(emitter);
    emitter.instruction("ret");                                                 // return to the caller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Object traversal restores an actual header from candidate slots before reading class data.
    #[test]
    fn aarch64_candidate_object_restores_resolve_vector_slots() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64"] {
            for pic in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emitter.pic_data_refs = pic;
                emit_gc_collect_cycles(&mut emitter);
                let output = emitter.output();
                for phase in ["count_object_restore", "count_dynamic_restore"] {
                    let end = output.find(&format!("__rt_gc_{phase}_header_ready:")).unwrap();
                    let begin = output[..end].rfind("ldr x12, [sp").unwrap();
                    assert!(output[begin..end].contains("ldr x12, [x12]"), "{name}, PIC={pic}, {phase}");
                    assert!(output[end..].find("add x12, x12, #16").unwrap()
                        < output[end..].find("ldr x14, [x12]").unwrap(), "{name}, {phase}");
                }
            }
        }
    }

    #[test]
    /// Verifies suppressed collection leaves the active flag unset on every AArch64 target.
    fn suppressed_aarch64_collection_does_not_set_active_flag() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_gc_collect_cycles(&mut emitter);
            let output = emitter.output();
            let suppression = output.find("_gc_release_suppressed").unwrap();
            let skip = output[suppression..].find("cbnz x10, __rt_gc_collect_cycles_done").unwrap() + suppression;
            let active = output[skip..].find("str x10, [x9]").unwrap() + skip;
            assert!(skip < active, "{name}");
            assert!(!output[..skip].contains("str x10, [x9]"), "{name}");
        }
    }

    #[test]
    /// Verifies AArch64 cycle-collector counters and cleanup state use distinct frame slots.
    fn aarch64_collector_keeps_count_rescan_and_cleanup_in_separate_frame_slots() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_gc_collect_cycles(&mut emitter);
            let output = emitter.output();
            assert!(output.contains("sub sp, sp, #128"), "{name}");
            assert!(output.contains("str xzr, [sp, #96]"), "{name}: rescan state");
            assert!(output.contains("str xzr, [sp, #104]"), "{name}: pending exception");
            assert!(output.contains("str x10, [sp, #112]"), "{name}: suppression state");
            let restore = output.rfind("ldr x0, [sp, #80]").unwrap();
            let rethrow = output.rfind("b __rt_gc_rethrow_pending").unwrap();
            assert!(restore < rethrow, "{name}: collected count survives cleanup");
            assert!(output.contains("add sp, sp, #128"), "{name}");
        }
    }
}

/// Branches to `label` when the refcount word in `refcount` marks a block parked on the free list.
///
/// A freed block's refcount word holds `HEAP_FREE_REFCOUNT_MARK`, not zero, and its kind word is
/// zero. Taking it for a live candidate stamped the candidate bit into that kind word, which the
/// heap-debug free-list validator then reported as corruption on the next allocation (every
/// `unset()` inside `eval()` followed by a collection). `w16` is free across these scans.
pub(crate) fn emit_skip_parked_block(emitter: &mut Emitter, refcount: &str, label: &str) {
    let mark = crate::codegen_support::sentinels::HEAP_FREE_REFCOUNT_MARK;
    emitter.instruction(&format!("mov w16, #{:#x}", mark & 0xffff));             // materialize the parked-block refcount marker
    emitter.instruction(&format!("movk w16, #{:#x}, lsl #16", mark >> 16));     // complete the 32-bit parked-block marker
    emitter.instruction(&format!("cmp {refcount}, w16"));                        // is this block parked on the free list?
    emitter.instruction(&format!("b.eq {label}"));                               // parked blocks are not live collector nodes
}

/// x86_64 twin of [`emit_skip_parked_block`]: `operand` is the 32-bit refcount (a register or a
/// `DWORD PTR` header operand).
pub(crate) fn emit_skip_parked_block_x86(emitter: &mut Emitter, operand: &str, label: &str) {
    let mark = crate::codegen_support::sentinels::HEAP_FREE_REFCOUNT_MARK;
    emitter.instruction(&format!("cmp {operand}, {mark:#x}"));                   // is this block parked on the free list?
    emitter.instruction(&format!("je {label}"));                                 // parked blocks are not live collector nodes
}
