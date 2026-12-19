//! Purpose:
//! Emits the `__rt_gc_mark_reachable`, `__rt_gc_mark_reachable_done` runtime helper assembly for gc mark reachable.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `elephc::codegen_support::runtime::emitters::emit_runtime()` via `elephc::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - GC helpers must honor cycle-collection suppression, mark bits, and parent/child references without double-releasing values.

use crate::{hash_layout, gc_candidates::proofs};
use crate::Emitter;
use crate::Arch;
use crate::layout::emit_branch_if_null_container;

/// Emits the `__rt_gc_mark_reachable` runtime helper.
///
/// Recursively traverses the PHP heap graph from a root value pointer, marking every
/// transitively reachable refcounted heap block as `reachable` by setting bit 16 in the
/// heap kind word. Already-marked nodes are skipped to avoid infinite recursion on cycles.
///
/// # Arguments
/// * `emitter` - target-specific assembly emitter
///
/// # ABI (ARM64)
/// * Input: x0 = heap-backed value pointer (caller-saved)
/// * Output: none (void - side effect only: reachable bits written to heap header)
///
/// # Invariants
/// * Null, non-heap, freed, and non-refcounted pointers are rejected early and return immediately.
/// * Only heap kinds 2–5 (indexed array, hash, object, boxed mixed) are traversed.
/// * Array traversal only recurses into refcounted payloads (value_type 4–7).
/// * Hash traversal only recurses into entries whose runtime value_tag is heap-backed (4–7).
/// * Object traversal consults the emitted per-class `_class_gc_desc_ptrs` table.
pub fn emit_gc_mark_reachable(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emit_gc_mark_reachable_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: gc_mark_reachable ---");
    emitter.label_global("__rt_gc_mark_reachable");
    super::gc_candidates::load(emitter, "x17", "r11", "_gc_candidates_gathering");
    // -- reuse one child visitor for marking, suspect discovery and rooted proof construction --
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("cbz x17, __rt_gc_mark_normal");                    // keep ordinary reachability traversal on its existing path
        emitter.instruction("cmp x17, #3");                                     // complete cache construction records a spanning-tree edge
        emitter.instruction("b.eq __rt_gc_mark_proof");                         // select proof recording without recursive expansion
        emitter.instruction("cmp x17, #2");                                     // current root discovery anchors only immediate children
        emitter.instruction("b.ne __rt_gc_mark_discover");                      // suspect discovery records ordinary candidate members
        emitter.instruction("b __rt_gc_candidate_anchor");                      // treat a real root's direct ownership as a current proof
        emitter.label("__rt_gc_mark_proof");
        emitter.instruction("b __rt_gc_proof_record");                          // append one non-owning rooted proof record
        emitter.label("__rt_gc_mark_discover");
        emitter.instruction("b __rt_gc_candidate_seed");                        // expand the candidate frontier iteratively
        emitter.label("__rt_gc_mark_normal");
    } else {
        emitter.instruction("test r11, r11");                                   // distinguish ordinary marking from graph-discovery modes
        emitter.instruction("jz __rt_gc_mark_normal");                          // keep ordinary reachability on its existing path
        emitter.instruction("cmp r11, 3");                                      // complete cache construction records a spanning-tree edge
        emitter.instruction("je __rt_gc_mark_proof");                           // select proof recording without recursive expansion
        emitter.instruction("cmp r11, 2");                                      // current root discovery anchors immediate owned children
        emitter.instruction("jne __rt_gc_candidate_seed");                      // suspect discovery expands its ordinary frontier
        emitter.instruction("jmp __rt_gc_candidate_anchor");                    // establish current direct-child liveness
        emitter.label("__rt_gc_mark_proof");
        emitter.instruction("jmp __rt_gc_proof_record");                        // append one non-owning rooted proof record
        emitter.label("__rt_gc_mark_normal");
    }

    // -- reject null, non-heap, freed, and non-refcounted values --
    emitter.instruction("cbz x0, __rt_gc_mark_reachable_done");                 // ignore null roots
    crate::abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("cmp x0, x9");                                          // is the pointer below the heap buffer?
    emitter.instruction("b.lo __rt_gc_mark_reachable_done");                    // only heap pointers can be marked
    crate::abi::emit_symbol_address(emitter, "x10", "_heap_off");
    emitter.instruction("ldr x10, [x10]");                                      // load the current heap offset
    emitter.instruction("add x10, x9, x10");                                    // compute the current heap end
    emitter.instruction("cmp x0, x10");                                         // is the pointer at or beyond the heap end?
    emitter.instruction("b.hs __rt_gc_mark_reachable_done");                    // invalid pointers are ignored
    emitter.instruction("ldr w11, [x0, #-12]");                                 // load the current refcount from the heap header
    emitter.instruction("cbz w11, __rt_gc_mark_reachable_done");                // freed blocks are not part of the live graph
    emitter.instruction("ldr x11, [x0, #-8]");                                  // load the full kind word with transient GC metadata
    emitter.instruction("and x12, x11, #0xff");                                 // isolate the low-byte heap kind tag
    crate::heap_kind::emit_compare_kind(emitter, "x12", crate::layout::ARRAY_KIND); // is this at least an indexed array?
    emitter.instruction("b.lo __rt_gc_mark_reachable_done");                    // strings/raw values are not traversed by cycle collection
    crate::heap_kind::emit_compare_kind(emitter, "x12", crate::layout::MIXED_KIND); // is this within the array/hash/object/mixed range?
    emitter.instruction("b.ls __rt_gc_mark_reachable_known");                   // accept existing graph containers
    crate::heap_kind::emit_compare_kind(emitter, "x12", crate::layout::CALLABLE_KIND); // callable descriptors own graph captures
    emitter.instruction("b.eq __rt_gc_mark_reachable_known");                   // accept callable nodes before the reference-cell fallback
    crate::heap_kind::emit_compare_kind(emitter, "x12", crate::layout::REFERENCE_CELL_KIND); // include independently owned reference cells
    emitter.instruction("b.ne __rt_gc_mark_reachable_done");                    // other heap shapes have no traced children
    emitter.label("__rt_gc_mark_reachable_known");
    if emitter.arch() == Arch::AArch64 {
        super::gc_candidates::load(emitter, "x17", "r8", "_gc_candidates_enabled");
        emitter.instruction("cbz x17, __rt_gc_mark_snapshot_ready");            // legacy marking retains its full-heap behavior
        emitter.instruction("tbz x11, #17, __rt_gc_mark_reachable_done");       // excluded nodes stay external to the candidate snapshot
    } else {
        super::gc_candidates::load(emitter, "x17", "r8", "_gc_candidates_enabled");
        emitter.instruction("test r8, r8");                                     // restrict application marking to the prepared closure
        emitter.instruction("jz __rt_gc_mark_snapshot_ready");                  // legacy marking retains its full-heap behavior
        emitter.instruction("test r11, 0x20000");                               // test this node's current snapshot membership
        emitter.instruction("jz __rt_gc_mark_reachable_done");                  // outside owners need no traversal in this collection
    }
    emitter.label("__rt_gc_mark_snapshot_ready");

    // -- stop recursion when this node is already marked reachable --
    emitter.instruction("mov x13, #1");                                         // prepare a single-bit reachable mask
    emitter.instruction("lsl x13, x13, #16");                                   // x13 = GC reachable bit inside the kind word
    emitter.instruction("tst x11, x13");                                        // has this node already been marked reachable?
    emitter.instruction("b.ne __rt_gc_mark_reachable_done");                    // skip duplicate work on already-marked nodes
    emitter.instruction("orr x11, x11, x13");                                   // set the reachable bit for this heap node
    emitter.instruction("str x11, [x0, #-8]");                                  // persist the reachable mark in the heap header
    super::gc_host_roots::stop_at_exported_object(emitter);
    super::gc_mark_stack::emit_visit_or_enqueue(emitter);

    emitter.label_shared("__rt_gc_visit_children");
    emitter.instruction("ldr x11, [x0, #-8]");                                  // direct discovery entry shares the existing one-hop child layouts
    // -- set up stack frame for recursive child traversal --
    // Stack layout:
    //   [sp, #0]  = current node pointer
    //   [sp, #8]  = full kind word
    //   [sp, #16] = loop/count slot
    //   [sp, #24] = loop index
    //   [sp, #32] = descriptor/value tag scratch
    //   [sp, #48] = saved x29
    //   [sp, #56] = saved x30
    emitter.instruction("sub sp, sp, #64");                                     // allocate a recursive traversal frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // set up the new frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the current node pointer
    emitter.instruction("str x11, [sp, #8]");                                   // save the current kind word for dispatch

    // -- dispatch on the uniform heap kind --
    emitter.instruction("and x12, x11, #0xff");                                 // reload the low-byte heap kind tag
    crate::heap_kind::emit_compare_kind(emitter, "x12", crate::layout::ARRAY_KIND); // is this an indexed array?
    emitter.instruction("b.eq __rt_gc_mark_reachable_array");                   // traverse array children
    crate::heap_kind::emit_compare_kind(emitter, "x12", crate::layout::HASH_KIND); // is this an associative array / hash?
    emitter.instruction("b.eq __rt_gc_mark_reachable_hash");                    // traverse hash children
    crate::heap_kind::emit_compare_kind(emitter, "x12", crate::layout::MIXED_KIND); // is this a boxed mixed cell?
    emitter.instruction("b.eq __rt_gc_mark_reachable_mixed");                   // traverse the boxed mixed child if it is heap-backed
    crate::heap_kind::emit_compare_kind(emitter, "x12", crate::layout::CALLABLE_KIND); // callable descriptors own graph captures
    emitter.instruction("b.eq __rt_gc_mark_reachable_callable");                // select callable traversal or ownership dispatch
    crate::heap_kind::emit_compare_kind(emitter, "x12", crate::layout::REFERENCE_CELL_KIND); // cell nodes store a typed low-word child
    emitter.instruction("b.eq __rt_gc_mark_reachable_reference");               // trace the reference payload without object metadata
    emitter.instruction("b __rt_gc_mark_reachable_object");                     // remaining refcounted kind 4 is an object
    emitter.label("__rt_gc_mark_reachable_callable");
    emitter.instruction("mov x1, #0");                                          // no exact candidate is selected during child marking
    emitter.instruction("mov x2, #1");                                          // shared callable traversal follows the active gathering mode
    emitter.instruction("bl __rt_gc_callable_children");                        // trace capture owners before completing this callable node
    emitter.instruction("b __rt_gc_mark_reachable_return");                     // preserve the ordinary visitor frame and return contract
    emitter.label("__rt_gc_mark_reachable_reference");
    emitter.instruction("ubfx x12, x11, #8, #7");                               // read the reference cell payload shape
    crate::emit_compare_value_tag(emitter, "x12", crate::REFCOUNTED_VALUE_TAGS.first()); // scalar and string cell payloads cannot own graph edges
    emitter.instruction("b.lo __rt_gc_mark_reachable_return");                  // the cell itself is marked and has no traced child
    crate::emit_compare_value_tag(emitter, "x12", crate::ValueTag::CALLABLE);  // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_mark_reachable_callable_tag_150");        // admit callable ownership without admitting scalar tags
    crate::emit_compare_value_tag(emitter, "x12", crate::REFCOUNTED_VALUE_TAGS.last()); // only container and boxed children require tracing
    emitter.instruction("b.hi __rt_gc_mark_reachable_return");                  // ignore non-graph payload descriptors
    emitter.label("__rt_gc_mark_reachable_callable_tag_150");
    proofs::slot(emitter, "reference", None, 0);
    emitter.instruction("ldr x0, [x0]");                                        // follow the reference cell's single contained child
    emitter.instruction("bl __rt_gc_mark_reachable");                           // mark the payload graph reachable through the alias
    emitter.instruction("b __rt_gc_mark_reachable_return");                     // restore the cell traversal frame

    // -- array traversal: only arrays tagged with refcounted element payloads contain graph edges --
    emitter.label("__rt_gc_mark_reachable_array");
    emitter.instruction("lsr x12, x11, #8");                                    // move the packed array value_type tag into the low bits
    emitter.instruction("and x12, x12, #0x7f");                                 // isolate the packed array value_type tag without the persistent COW flag
    crate::emit_compare_array_value_type(emitter, "x12", crate::ValueTag::INDEXED_ARRAY); // is this an array-of-arrays payload?
    emitter.instruction("b.eq __rt_gc_mark_reachable_array_setup");             // traverse nested array payloads
    crate::emit_compare_array_value_type(emitter, "x12", crate::ValueTag::ASSOC_ARRAY); // is this an array-of-hashes payload?
    emitter.instruction("b.eq __rt_gc_mark_reachable_array_setup");             // traverse nested hash payloads
    crate::emit_compare_array_value_type(emitter, "x12", crate::ValueTag::OBJECT); // is this an array-of-objects payload?
    emitter.instruction("b.eq __rt_gc_mark_reachable_array_setup");             // traverse nested object payloads
    crate::emit_compare_array_value_type(emitter, "x12", crate::ValueTag::CALLABLE); // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_mark_reachable_callable_tag_167");        // admit callable ownership without admitting scalar tags
    crate::emit_compare_array_value_type(emitter, "x12", crate::ValueTag::MIXED); // is this an array-of-mixed payload?
    emitter.instruction("b.ne __rt_gc_mark_reachable_return");                  // scalar/string arrays contribute no refcounted edges
    emitter.label("__rt_gc_mark_reachable_callable_tag_167");

    emitter.label("__rt_gc_mark_reachable_array_setup");
    emitter.instruction("ldr x9, [x0]");                                        // load the array length from the array header
    emitter.instruction("str x9, [sp, #16]");                                   // save the array length for the loop bound
    emitter.instruction("str xzr, [sp, #24]");                                  // initialize the array index to zero
    emitter.label("__rt_gc_mark_reachable_array_loop");
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the current array index
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the array length
    emitter.instruction("cmp x9, x10");                                         // have we visited every array element?
    emitter.instruction("b.ge __rt_gc_mark_reachable_return");                  // finish once the array elements are exhausted
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the array pointer
    emitter.instruction("lsl x11, x9, #3");                                     // compute the byte offset for an 8-byte child slot
    emitter.instruction("add x11, x11, #24");                                   // skip the 24-byte array header
    proofs::slot(emitter, "array", Some(("x11", "r8", 0)), 0);
    emitter.instruction("ldr x0, [x10, x11]");                                  // load the nested heap child pointer
    emit_branch_if_null_container(
        emitter,
        "x0",
        "x10",
        "__rt_gc_mark_reachable_array_next",
    );
    emitter.instruction("str x9, [sp, #24]");                                   // preserve the array index across recursion
    emitter.instruction("bl __rt_gc_mark_reachable");                           // validate and recursively mark the nested child reachable
    emitter.instruction("ldr x9, [sp, #24]");                                   // restore the array index after recursion
    emitter.label("__rt_gc_mark_reachable_array_next");
    emitter.instruction("add x9, x9, #1");                                      // advance to the next array element
    emitter.instruction("str x9, [sp, #24]");                                   // save the updated array index
    emitter.instruction("b __rt_gc_mark_reachable_array_loop");                 // continue traversing array elements

    // -- hash traversal: inspect each entry's runtime value_tag for graph edges --
    emitter.label("__rt_gc_mark_reachable_hash");
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the hash capacity from the header
    emitter.instruction("str x9, [sp, #16]");                                   // save the hash capacity for the scan loop
    emitter.instruction("str xzr, [sp, #24]");                                  // initialize the slot index to zero
    emitter.label("__rt_gc_mark_reachable_hash_loop");
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the current slot index
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the hash capacity
    emitter.instruction("cmp x9, x10");                                         // have we scanned every hash slot?
    emitter.instruction("b.ge __rt_gc_mark_reachable_return");                  // finish once all slots have been scanned
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the hash pointer
    emitter.instruction("mov x11, #64");                                        // each hash entry occupies 64 bytes with per-entry tags and insertion-order links
    hash_layout::emit_entry_address(emitter, "x11", "x10", "x9");
    emitter.instruction("ldr x12, [x11]");                                      // load the occupied flag for this slot
    emitter.instruction("cmp x12, #1");                                         // is this hash slot occupied?
    emitter.instruction("b.ne __rt_gc_mark_reachable_hash_next");               // skip empty or tombstone slots
    emitter.instruction("ldr x12, [x11, #40]");                                 // load this entry's runtime value_tag
    crate::emit_compare_array_value_type(emitter, "x12", crate::REFCOUNTED_VALUE_TAGS.first()); // does this entry hold a heap-backed child?
    emitter.instruction("b.lo __rt_gc_mark_reachable_hash_next");               // scalar/string entries contribute no graph edges
    crate::emit_compare_array_value_type(emitter, "x12", crate::ValueTag::REFERENCE_CELL); // is this entry a member of a PHP reference set?
    emitter.instruction("b.eq __rt_gc_mark_reachable_hash_child");              // managed reference cells are ordinary graph edges
    crate::emit_compare_array_value_type(emitter, "x12", crate::ValueTag::CALLABLE); // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_mark_reachable_callable_tag_219");        // admit callable ownership without admitting scalar tags
    crate::emit_compare_array_value_type(emitter, "x12", crate::REFCOUNTED_VALUE_TAGS.last()); // do the entry tags stay within the heap-backed range?
    emitter.instruction("b.hi __rt_gc_mark_reachable_hash_next");               // unknown tags are ignored by the cycle collector
    emitter.label("__rt_gc_mark_reachable_callable_tag_219");
    emitter.label("__rt_gc_mark_reachable_hash_child");
    proofs::slot(emitter, "hash", Some(("x9", "rcx", 0)), 0);
    emitter.instruction("ldr x0, [x11, #24]");                                  // load the refcounted child pointer from the value payload
    emitter.instruction("str x9, [sp, #24]");                                   // preserve the slot index across recursion
    emitter.instruction("bl __rt_gc_mark_reachable");                           // recursively mark the nested child reachable
    emitter.instruction("ldr x9, [sp, #24]");                                   // restore the slot index after recursion
    emitter.label("__rt_gc_mark_reachable_hash_next");
    emitter.instruction("add x9, x9, #1");                                      // advance to the next hash slot
    emitter.instruction("str x9, [sp, #24]");                                   // save the updated slot index
    emitter.instruction("b __rt_gc_mark_reachable_hash_loop");                  // continue traversing hash entries

    // -- mixed traversal includes any additional edges owned by an eval handle --
    emitter.label("__rt_gc_mark_reachable_mixed");
    emitter.instruction("ldr x12, [x0]");                                       // load the boxed mixed runtime value_tag
    crate::emit_compare_value_tag(emitter, "x12", crate::ValueTag::RESOURCE);
    emitter.instruction("b.eq __rt_gc_mark_reachable_resource");                // visit the PHP cells retained by this resource
    crate::emit_compare_value_tag(emitter, "x12", crate::REFCOUNTED_VALUE_TAGS.first()); // does the boxed value hold a heap-backed child?
    emitter.instruction("b.lo __rt_gc_mark_reachable_return");                  // scalar/string/null mixed payloads contribute no graph edges
    crate::emit_compare_value_tag(emitter, "x12", crate::ValueTag::CALLABLE);  // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_mark_reachable_callable_tag_237");        // admit callable ownership without admitting scalar tags
    crate::emit_compare_value_tag(emitter, "x12", crate::REFCOUNTED_VALUE_TAGS.last()); // do boxed mixed tags stay within the heap-backed range?
    emitter.instruction("b.hi __rt_gc_mark_reachable_return");                  // unknown boxed tags are ignored by the collector
    emitter.label("__rt_gc_mark_reachable_callable_tag_237");
    proofs::slot(emitter, "box", None, 8);
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed heap child pointer
    emitter.instruction("bl __rt_gc_mark_reachable");                           // recursively mark the boxed child reachable
    emitter.instruction("b __rt_gc_mark_reachable_return");                     // mixed traversal is complete

    emitter.label("__rt_gc_mark_reachable_resource");
    proofs::slot(emitter, "resource", None, -1);
    emitter.instruction("mov x1, xzr");                                         // marking does not select a single candidate
    emitter.instruction("mov x2, #1");                                          // recursively mark the borrowed children
    crate::abi::emit_call_label(emitter, crate::gc_eval_object_children::RESOURCE_CHILDREN);
    emitter.instruction("b __rt_gc_mark_reachable_return");                     // the resource edges are covered

    // -- object traversal: consult the emitted per-class property descriptor table --
    emitter.label("__rt_gc_mark_reachable_object");
    proofs::slot(emitter, "opaque", None, -1);
    emitter.instruction("mov x1, xzr");                                         // marking does not select a single candidate node
    emitter.instruction("mov x2, #1");                                          // select recursive reachability traversal
    emitter.instruction("bl __rt_gc_object_children");                          // visit retained receiver cells after marking their parent object
    emitter.instruction("ldr x0, [sp]");                                        // restore the owning object before the fixed-property walk
    emitter.instruction("ldr x10, [x0]");                                       // load the runtime class_id from the object payload
    crate::abi::emit_symbol_address(emitter, "x11", "_class_gc_desc_count");
    emitter.instruction("ldr x11, [x11]");                                      // load the number of emitted class descriptors
    emitter.instruction("cmp x10, x11");                                        // is the class_id within range?
    emitter.instruction("b.hs __rt_gc_mark_reachable_return");                  // invalid class ids contribute no traversable edges
    crate::abi::emit_symbol_address(emitter, "x11", "_class_object_payload_sizes");
    emitter.instruction("ldr x9, [x11, x10, lsl #3]");                          // load the class-declared payload size, not reused heap capacity
    crate::abi::emit_symbol_address(emitter, "x11", "_class_object_dynamic_prop_flags");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // load whether the layout includes a dynamic-property tail
    emitter.instruction("sub x9, x9, #8");                                      // subtract the leading class_id field
    emitter.instruction("sub x9, x9, x11, lsl #3");                             // exclude the optional eight-byte dynamic-property tail
    emitter.instruction("lsr x9, x9, #4");                                      // divide the fixed property region by 16 bytes per slot
    emitter.instruction("str x9, [sp, #16]");                                   // save the authoritative property count for the loop bound
    crate::abi::emit_symbol_address(emitter, "x11", "_class_gc_desc_ptrs");
    emitter.instruction("lsl x12, x10, #3");                                    // scale class_id by 8 bytes per descriptor pointer
    emitter.instruction("ldr x11, [x11, x12]");                                 // load the property-tag descriptor pointer
    emitter.instruction("str x11, [sp, #32]");                                  // save the property-tag descriptor pointer
    emitter.instruction("str xzr, [sp, #24]");                                  // initialize the property index to zero
    emitter.label("__rt_gc_mark_reachable_object_loop");
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the current property index
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the property count
    emitter.instruction("cmp x9, x10");                                         // have we scanned every property?
    emitter.instruction("b.ge __rt_gc_mark_reachable_object_dynamic");          // visit the dynamic-property hash after fixed slots
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the object pointer
    emitter.instruction("mov x11, #16");                                        // each property slot occupies 16 bytes
    emitter.instruction("mul x11, x9, x11");                                    // compute the byte offset for this property slot
    emitter.instruction("add x11, x11, #8");                                    // skip the leading class_id field
    emitter.instruction("ldr x13, [sp, #32]");                                  // reload the descriptor pointer for this property slot
    emitter.instruction("ldrb w13, [x13, x9]");                                 // load the compile-time property tag
    crate::reference_cells::property::emit_conditional_edge(
        emitter, "x13", "x10", "x11", false,
        "__rt_gc_mark_reachable_object_child", "__rt_gc_mark_reachable_object_next",
    );
    crate::emit_compare_value_tag(emitter, "x13", crate::ValueTag::REFERENCE_CELL); // owned property references are cell graph edges
    emitter.instruction("b.eq __rt_gc_mark_reachable_object_child");            // follow the object-to-cell ownership edge
    crate::emit_compare_value_tag(emitter, "x13", crate::ValueTag::INDEXED_ARRAY); // is this a compile-time indexed-array property?
    emitter.instruction("b.eq __rt_gc_mark_reachable_object_child");            // recurse into nested array properties
    crate::emit_compare_value_tag(emitter, "x13", crate::ValueTag::ASSOC_ARRAY); // is this a compile-time associative-array property?
    emitter.instruction("b.eq __rt_gc_mark_reachable_object_child");            // recurse into nested hash properties
    crate::emit_compare_value_tag(emitter, "x13", crate::ValueTag::OBJECT);    // is this a compile-time object property?
    emitter.instruction("b.eq __rt_gc_mark_reachable_object_child");            // recurse into compile-time object properties
    crate::emit_compare_value_tag(emitter, "x13", crate::ValueTag::CALLABLE);  // callable slots own descriptors with managed capture graphs
    emitter.instruction("b.eq __rt_gc_mark_reachable_callable_tag_288");        // admit callable ownership without admitting scalar tags
    crate::emit_compare_value_tag(emitter, "x13", crate::ValueTag::MIXED);     // is this a compile-time mixed property?
    emitter.instruction("b.ne __rt_gc_mark_reachable_object_next");             // scalar and string properties contribute no refcounted edges
    emitter.label("__rt_gc_mark_reachable_callable_tag_288");
    // Mixed properties own a boxed cell; its visitor inspects the runtime payload tag.
    emitter.label("__rt_gc_mark_reachable_object_child");
    proofs::slot(emitter, "object", Some(("x11", "r8", 0)), 0);
    emitter.instruction("ldr x0, [x10, x11]");                                  // load the nested child pointer from the property slot
    emitter.instruction("str x9, [sp, #24]");                                   // preserve the property index across recursion
    emitter.instruction("bl __rt_gc_mark_reachable");                           // recursively mark the nested child reachable
    emitter.instruction("ldr x9, [sp, #24]");                                   // restore the property index after recursion
    emitter.label("__rt_gc_mark_reachable_object_next");
    emitter.instruction("add x9, x9, #1");                                      // advance to the next property slot
    emitter.instruction("str x9, [sp, #24]");                                   // save the updated property index
    emitter.instruction("b __rt_gc_mark_reachable_object_loop");                // continue traversing object properties

    // -- a reachable object keeps its dynamic-property hash and descendants alive --
    emitter.label("__rt_gc_mark_reachable_object_dynamic");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object after recursive fixed-slot visits
    emitter.instruction("ldr x10, [x0]");                                       // read the already-validated runtime class id
    crate::abi::emit_symbol_address(emitter, "x11", "_class_object_dynamic_prop_flags");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // test whether this layout owns a dynamic-property tail
    emitter.instruction("cbz x11, __rt_gc_mark_reachable_return");              // fixed-only objects have no extra child
    crate::abi::emit_symbol_address(emitter, "x11", "_class_object_payload_sizes");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // use the class layout rather than recycled allocation capacity
    emitter.instruction("sub x11, x11, #8");                                    // locate the final payload word containing the hash
    proofs::slot(emitter, "dynamic", Some(("x11", "r8", 0)), 0);
    emitter.instruction("ldr x0, [x0, x11]");                                   // load the owned dynamic-property hash
    emitter.instruction("bl __rt_gc_mark_reachable");                           // retain reachability through dynamic properties

    emitter.label("__rt_gc_mark_reachable_return");
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // tear down the recursive traversal frame

    emitter.label("__rt_gc_mark_reachable_done");
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the x86_64 Linux variant of the `__rt_gc_mark_reachable` runtime helper.
 ///
 /// Identical in behavior to `emit_gc_mark_reachable` but targets the x86_64 SYS-V ABI.
 /// Uses callee-saved frame pointer (rbp) and a 48-byte traversal frame instead of ARM64's
 /// caller-saved register convention.
 ///
 /// # Arguments
 /// * `emitter` - x86_64 assembly emitter
 ///
 /// # ABI (x86_64 SYS-V)
 /// * Input: rax = heap-backed value pointer (caller-saved, clobbered by recursive calls)
 /// * Output: none (void - side effect only: reachable bits written to heap header)
 ///
 /// # Invariants
 /// * Same traversal invariants as ARM64 variant: null, non-heap, freed, and non-refcounted
 ///   pointers are rejected early. Only heap kinds 2–5 are traversed.
 /// * Reachable bit is bit 16 (0x10000) inside the heap kind word at offset -8 from the pointer.
 /// * Recursive traversal frame: `[rbp - 8]` = node, `[rbp - 16]` = kind word, `[rbp - 24]` = loop bound,
 ///   `[rbp - 32]` = loop index, `[rbp - 40]` = descriptor pointer.
fn emit_gc_mark_reachable_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: gc_mark_reachable ---");
    emitter.label_global("__rt_gc_mark_reachable");
    super::gc_candidates::load(emitter, "x17", "r11", "_gc_candidates_gathering");
    // -- reuse one child visitor for marking, suspect discovery and rooted proof construction --
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("cbz x17, __rt_gc_mark_normal");                    // keep ordinary reachability traversal on its existing path
        emitter.instruction("cmp x17, #3");                                     // complete cache construction records a spanning-tree edge
        emitter.instruction("b.eq __rt_gc_mark_proof");                         // select proof recording without recursive expansion
        emitter.instruction("cmp x17, #2");                                     // current root discovery anchors only immediate children
        emitter.instruction("b.ne __rt_gc_mark_discover");                      // suspect discovery records ordinary candidate members
        emitter.instruction("b __rt_gc_candidate_anchor");                      // treat a real root's direct ownership as a current proof
        emitter.label("__rt_gc_mark_proof");
        emitter.instruction("b __rt_gc_proof_record");                          // append one non-owning rooted proof record
        emitter.label("__rt_gc_mark_discover");
        emitter.instruction("b __rt_gc_candidate_seed");                        // expand the candidate frontier iteratively
        emitter.label("__rt_gc_mark_normal");
    } else {
        emitter.instruction("test r11, r11");                                   // distinguish ordinary marking from graph-discovery modes
        emitter.instruction("jz __rt_gc_mark_normal");                          // keep ordinary reachability on its existing path
        emitter.instruction("cmp r11, 3");                                      // complete cache construction records a spanning-tree edge
        emitter.instruction("je __rt_gc_mark_proof");                           // select proof recording without recursive expansion
        emitter.instruction("cmp r11, 2");                                      // current root discovery anchors immediate owned children
        emitter.instruction("jne __rt_gc_candidate_seed");                      // suspect discovery expands its ordinary frontier
        emitter.instruction("jmp __rt_gc_candidate_anchor");                    // establish current direct-child liveness
        emitter.label("__rt_gc_mark_proof");
        emitter.instruction("jmp __rt_gc_proof_record");                        // append one non-owning rooted proof record
        emitter.label("__rt_gc_mark_normal");
    }

    // -- reject null, non-heap, freed, and non-refcounted values --
    emitter.instruction("test rax, rax");                                       // ignore null roots because they do not identify a heap-backed graph node
    emitter.instruction("jz __rt_gc_mark_reachable_done");                      // null roots need no traversal work
    crate::abi::emit_symbol_address(emitter, "r8", "_heap_buf");
    emitter.instruction("cmp rax, r8");                                         // is the candidate pointer below the managed heap buffer?
    emitter.instruction("jb __rt_gc_mark_reachable_done");                      // only heap-backed values participate in cycle traversal
    crate::abi::emit_symbol_address(emitter, "r9", "_heap_off");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // load the current heap bump offset before computing the managed heap end
    emitter.instruction("lea r9, [r8 + r9]");                                   // compute the current heap end from the heap base plus bump offset
    emitter.instruction("cmp rax, r9");                                         // is the candidate pointer at or beyond the current heap end?
    emitter.instruction("jae __rt_gc_mark_reachable_done");                     // pointers outside the live heap window are ignored
    emitter.instruction("mov r10d, DWORD PTR [rax - 12]");                      // load the current block refcount from the uniform heap header
    emitter.instruction("test r10d, r10d");                                     // has this heap block already been freed?
    emitter.instruction("jz __rt_gc_mark_reachable_done");                      // freed blocks are not part of the live object graph
    emitter.instruction("mov r11, QWORD PTR [rax - 8]");                        // load the full kind word with any transient GC metadata
    emitter.instruction("mov rcx, r11");                                        // preserve the full kind word while isolating the uniform heap kind tag
    emitter.instruction("and rcx, 0xff");                                       // isolate the low-byte uniform heap kind tag from the packed metadata word
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::ARRAY_KIND); // is this at least an indexed array?
    emitter.instruction("jb __rt_gc_mark_reachable_done");                      // strings and raw buffers do not participate in cycle traversal
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::MIXED_KIND); // is this within the array/hash/object/mixed range?
    emitter.instruction("jbe __rt_gc_mark_reachable_known");                    // accept existing graph containers
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::CALLABLE_KIND); // callable descriptors own graph captures
    emitter.instruction("je __rt_gc_mark_reachable_known");                     // accept callable nodes before the reference-cell fallback
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::REFERENCE_CELL_KIND); // include independently owned reference cells
    emitter.instruction("jne __rt_gc_mark_reachable_done");                     // other heap shapes have no traced children
    emitter.label("__rt_gc_mark_reachable_known");
    if emitter.arch() == Arch::AArch64 {
        super::gc_candidates::load(emitter, "x17", "r8", "_gc_candidates_enabled");
        emitter.instruction("cbz x17, __rt_gc_mark_snapshot_ready");            // legacy marking retains its full-heap behavior
        emitter.instruction("tbz x11, #17, __rt_gc_mark_reachable_done");       // excluded nodes stay external to the candidate snapshot
    } else {
        super::gc_candidates::load(emitter, "x17", "r8", "_gc_candidates_enabled");
        emitter.instruction("test r8, r8");                                     // restrict application marking to the prepared closure
        emitter.instruction("jz __rt_gc_mark_snapshot_ready");                  // legacy marking retains its full-heap behavior
        emitter.instruction("test r11, 0x20000");                               // test this node's current snapshot membership
        emitter.instruction("jz __rt_gc_mark_reachable_done");                  // outside owners need no traversal in this collection
    }
    emitter.label("__rt_gc_mark_snapshot_ready");

    // -- stop recursion when this node is already marked reachable --
    emitter.instruction("test r11, 0x10000");                                   // has the collector already marked this node reachable during the current pass?
    emitter.instruction("jnz __rt_gc_mark_reachable_done");                     // yes - skip duplicate recursive work on an already-marked node
    emitter.instruction("or r11, 0x10000");                                     // set the x86_64 reachable bit inside the temporary GC metadata range
    emitter.instruction("mov QWORD PTR [rax - 8], r11");                        // persist the reachable mark in the heap header before traversing children
    super::gc_host_roots::stop_at_exported_object(emitter);
    super::gc_mark_stack::emit_visit_or_enqueue(emitter);

    emitter.label_shared("__rt_gc_visit_children");
    emitter.instruction("mov r11, QWORD PTR [rax - 8]");                        // direct discovery entry shares the existing one-hop child layouts
    emitter.instruction("mov rcx, r11");                                        // direct entry must initialize the dispatch kind independently
    emitter.instruction("and ecx, 0xff");                                       // keep only the physical graph-node kind
    // -- set up a traversal frame for recursive child scans --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving traversal locals
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame pointer for the recursive traversal locals
    emitter.instruction("sub rsp, 48");                                         // reserve traversal locals for the node pointer, kind word, counts, and loop indices
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the current node pointer across child-recursion calls
    emitter.instruction("mov QWORD PTR [rbp - 16], r11");                       // save the full kind word so packed array metadata remains available after recursion

    // -- dispatch on the uniform heap kind --
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::ARRAY_KIND); // is this an indexed array node?
    emitter.instruction("je __rt_gc_mark_reachable_array");                     // yes - traverse array children
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::HASH_KIND); // is this an associative-array / hash node?
    emitter.instruction("je __rt_gc_mark_reachable_hash");                      // yes - traverse hash entry children
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::MIXED_KIND); // is this a boxed mixed cell?
    emitter.instruction("je __rt_gc_mark_reachable_mixed");                     // yes - traverse the boxed child pointer if it is heap-backed
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::CALLABLE_KIND); // callable descriptors own graph captures
    emitter.instruction("je __rt_gc_mark_reachable_callable");                  // select callable traversal or ownership dispatch
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::REFERENCE_CELL_KIND); // cell nodes store a typed low-word child
    emitter.instruction("je __rt_gc_mark_reachable_reference");                 // trace the reference payload without object metadata
    emitter.instruction("jmp __rt_gc_mark_reachable_object");                   // the remaining refcounted heap kind is an object instance
    emitter.label("__rt_gc_mark_reachable_callable");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the descriptor through the C child visitor ABI
    emitter.instruction("xor esi, esi");                                        // no exact candidate is selected during child marking
    emitter.instruction("mov edx, 1");                                          // shared callable traversal follows the active gathering mode
    emitter.instruction("call __rt_gc_callable_children");                      // trace capture owners before completing this callable node
    emitter.instruction("jmp __rt_gc_mark_reachable_return");                   // preserve the ordinary visitor frame and return contract
    emitter.label("__rt_gc_mark_reachable_reference");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // reload the reference cell header
    emitter.instruction("shr rcx, 8");                                          // position the payload descriptor
    emitter.instruction("and ecx, 0x7f");                                       // discard collector flags and the heap marker
    crate::emit_compare_value_tag(emitter, "rcx", crate::REFCOUNTED_VALUE_TAGS.first()); // scalar and string cell payloads cannot own graph edges
    emitter.instruction("jb __rt_gc_mark_reachable_return");                    // the cell itself is marked and has no traced child
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::CALLABLE);  // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_mark_reachable_callable_tag_448");          // admit callable ownership without admitting scalar tags
    crate::emit_compare_value_tag(emitter, "rcx", crate::REFCOUNTED_VALUE_TAGS.last()); // only container and boxed children require tracing
    emitter.instruction("ja __rt_gc_mark_reachable_return");                    // ignore non-graph payload descriptors
    emitter.label("__rt_gc_mark_reachable_callable_tag_448");
    proofs::slot(emitter, "reference", None, 0);
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // follow the reference cell's single contained child
    emitter.instruction("call __rt_gc_mark_reachable");                         // mark the payload graph reachable through the alias
    emitter.instruction("jmp __rt_gc_mark_reachable_return");                   // restore the cell traversal frame

    // -- array traversal: only arrays with refcounted element payloads contain graph edges --
    emitter.label("__rt_gc_mark_reachable_array");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // reload the full array kind word before unpacking its runtime value_type tag
    emitter.instruction("shr rcx, 8");                                          // move the packed array value_type tag down into the low bits
    emitter.instruction("and rcx, 0x7f");                                       // isolate the array value_type without the persistent COW flag bit
    crate::emit_compare_array_value_type(emitter, "rcx", crate::ValueTag::INDEXED_ARRAY); // is this an array-of-arrays payload?
    emitter.instruction("jb __rt_gc_mark_reachable_return");                    // scalar and string arrays contribute no refcounted graph edges
    crate::emit_compare_array_value_type(emitter, "rcx", crate::ValueTag::CALLABLE); // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_mark_reachable_callable_tag_462");          // admit callable ownership without admitting scalar tags
    crate::emit_compare_array_value_type(emitter, "rcx", crate::REFCOUNTED_VALUE_TAGS.last()); // is this within the refcounted array payload range?
    emitter.instruction("ja __rt_gc_mark_reachable_return");                    // unknown array payload tags are ignored by the collector
    emitter.label("__rt_gc_mark_reachable_callable_tag_462");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the current array pointer before reading the array length
    emitter.instruction("mov rdx, QWORD PTR [rdx]");                            // load the array length from the array header
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the array length for the traversal loop bound
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // initialize the array element index to zero
    emitter.label("__rt_gc_mark_reachable_array_loop");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the current array element index after any recursive child traversal
    emitter.instruction("cmp rcx, QWORD PTR [rbp - 24]");                       // have we visited every array element in this heap node?
    emitter.instruction("jae __rt_gc_mark_reachable_return");                   // yes - finish once the array child scan is exhausted
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the current array pointer before computing the child slot address
    emitter.instruction("mov r8, rcx");                                         // preserve the logical array index while scaling it into a byte offset
    emitter.instruction("shl r8, 3");                                           // scale the array index by eight bytes per child pointer slot
    emitter.instruction("add r8, 24");                                          // skip the 24-byte array header to reach the child storage region
    proofs::slot(emitter, "array", Some(("x11", "r8", 0)), 0);
    emitter.instruction("mov rax, QWORD PTR [rdx + r8]");                       // load the nested heap child pointer from the current array element slot
    emitter.instruction("test rax, rax");                                       // is this array element null?
    emitter.instruction("jz __rt_gc_mark_reachable_array_next");                // yes - null child slots need no recursive marking
    emitter.instruction("call __rt_gc_mark_reachable");                         // recursively mark the nested child reachable from this array node
    emitter.label("__rt_gc_mark_reachable_array_next");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the current array index after any recursive traversal
    emitter.instruction("add rcx, 1");                                          // advance to the next array element in this heap node
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // persist the updated array index for the next loop iteration
    emitter.instruction("jmp __rt_gc_mark_reachable_array_loop");               // continue traversing array child pointers

    // -- hash traversal: inspect each occupied entry's runtime value tag for graph edges --
    emitter.label("__rt_gc_mark_reachable_hash");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the current hash pointer before reading its capacity
    emitter.instruction("mov rdx, QWORD PTR [rdx + 8]");                        // load the hash capacity from the hash header
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the hash capacity for the traversal loop bound
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // initialize the hash slot index to zero
    emitter.label("__rt_gc_mark_reachable_hash_loop");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the current hash slot index after any recursive child traversal
    emitter.instruction("cmp rcx, QWORD PTR [rbp - 24]");                       // have we scanned every hash entry slot?
    emitter.instruction("jae __rt_gc_mark_reachable_return");                   // yes - finish once the hash child scan is exhausted
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the current hash pointer before computing the entry address
    hash_layout::emit_entry_address(emitter, "r8", "rdx", "rcx");
    emitter.instruction("mov rdx, r8");                                         // retain the entry address across tag inspection
    emitter.instruction("cmp QWORD PTR [rdx], 1");                              // is this hash entry occupied?
    emitter.instruction("jne __rt_gc_mark_reachable_hash_next");                // skip empty or tombstone slots that carry no outgoing graph edge
    emitter.instruction("mov r8, QWORD PTR [rdx + 40]");                        // load the runtime value_tag stored for this hash entry
    crate::emit_compare_array_value_type(emitter, "r8", crate::REFCOUNTED_VALUE_TAGS.first()); // does this hash entry hold a heap-backed child?
    emitter.instruction("jb __rt_gc_mark_reachable_hash_next");                 // scalar and string hash entries contribute no refcounted graph edges
    crate::emit_compare_array_value_type(emitter, "r8", crate::ValueTag::REFERENCE_CELL); // is this entry a member of a PHP reference set?
    emitter.instruction("je __rt_gc_mark_reachable_hash_child");                // managed reference cells are ordinary graph edges
    crate::emit_compare_array_value_type(emitter, "r8", crate::ValueTag::CALLABLE); // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_mark_reachable_callable_tag_507");          // admit callable ownership without admitting scalar tags
    crate::emit_compare_array_value_type(emitter, "r8", crate::REFCOUNTED_VALUE_TAGS.last()); // is the value layout within the supported heap-backed range?
    emitter.instruction("ja __rt_gc_mark_reachable_hash_next");                 // unknown runtime tags are ignored by the collector
    emitter.label("__rt_gc_mark_reachable_callable_tag_507");
    emitter.label("__rt_gc_mark_reachable_hash_child");
    proofs::slot(emitter, "hash", Some(("x9", "rcx", 0)), 0);
    emitter.instruction("mov rax, QWORD PTR [rdx + 24]");                       // load the refcounted child pointer stored in the hash value payload
    emitter.instruction("call __rt_gc_mark_reachable");                         // recursively mark the nested hash child reachable
    emitter.label("__rt_gc_mark_reachable_hash_next");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the current hash slot index after any recursive traversal
    emitter.instruction("add rcx, 1");                                          // advance to the next hash slot in this heap node
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // persist the updated hash slot index for the next iteration
    emitter.instruction("jmp __rt_gc_mark_reachable_hash_loop");                // continue traversing hash entry child pointers

    // -- mixed traversal includes any additional edges owned by an eval handle --
    emitter.label("__rt_gc_mark_reachable_mixed");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the current mixed-box pointer before inspecting the boxed runtime tag
    emitter.instruction("mov rcx, QWORD PTR [rdx]");                            // load the boxed mixed runtime value_tag from the mixed cell header
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::RESOURCE);
    emitter.instruction("je __rt_gc_mark_reachable_resource");                  // visit the PHP cells retained by this resource
    crate::emit_compare_value_tag(emitter, "rcx", crate::REFCOUNTED_VALUE_TAGS.first()); // does the boxed mixed value hold a heap-backed child?
    emitter.instruction("jb __rt_gc_mark_reachable_return");                    // scalar, string, and null boxed payloads contribute no graph edges
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::CALLABLE);  // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_mark_reachable_callable_tag_525");          // admit callable ownership without admitting scalar tags
    crate::emit_compare_value_tag(emitter, "rcx", crate::REFCOUNTED_VALUE_TAGS.last()); // is the boxed mixed runtime tag within the supported heap-backed range?
    emitter.instruction("ja __rt_gc_mark_reachable_return");                    // unknown boxed runtime tags are ignored by the collector
    emitter.label("__rt_gc_mark_reachable_callable_tag_525");
    proofs::slot(emitter, "box", None, 8);
    emitter.instruction("mov rax, QWORD PTR [rdx + 8]");                        // load the boxed child pointer stored in the mixed cell payload
    emitter.instruction("call __rt_gc_mark_reachable");                         // recursively mark the boxed child reachable from this mixed node
    emitter.instruction("jmp __rt_gc_mark_reachable_return");                   // the mixed child scan is complete

    emitter.label("__rt_gc_mark_reachable_resource");
    proofs::slot(emitter, "resource", None, -1);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the marked resource cell using the C ABI
    emitter.instruction("xor esi, esi");                                        // marking does not select a single candidate
    emitter.instruction("mov edx, 1");                                          // recursively mark the borrowed children
    crate::abi::emit_call_label(emitter, crate::gc_eval_object_children::RESOURCE_CHILDREN);
    emitter.instruction("jmp __rt_gc_mark_reachable_return");                   // the resource edges are covered

    // -- object traversal: consult the emitted per-class property descriptor table --
    emitter.label("__rt_gc_mark_reachable_object");
    proofs::slot(emitter, "opaque", None, -1);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the already marked owning object using the C ABI
    emitter.instruction("xor esi, esi");                                        // marking does not select a single candidate node
    emitter.instruction("mov edx, 1");                                          // select recursive reachability traversal
    emitter.instruction("call __rt_gc_object_children");                        // visit retained receiver cells before the fixed-property walk
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the current object pointer before computing its property count
    emitter.instruction("mov rcx, QWORD PTR [rdx]");                            // load the runtime class_id stored at the start of the object payload
    crate::abi::emit_symbol_address(emitter, "r8", "_class_gc_desc_count");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // load the number of emitted class GC descriptors
    emitter.instruction("cmp rcx, r8");                                         // is the runtime class_id within the emitted descriptor table range?
    emitter.instruction("jae __rt_gc_mark_reachable_return");                   // invalid class ids contribute no traversable property metadata
    crate::abi::emit_symbol_address(emitter, "r8", "_class_object_payload_sizes");
    emitter.instruction("mov rax, QWORD PTR [r8 + rcx * 8]");                   // load the class-declared payload size, not reused heap capacity
    crate::abi::emit_symbol_address(emitter, "r8", "_class_object_dynamic_prop_flags");
    emitter.instruction("mov r9, QWORD PTR [r8 + rcx * 8]");                    // load whether the layout includes a dynamic-property tail
    emitter.instruction("sub rax, 8");                                          // subtract the leading class_id field
    emitter.instruction("shl r9, 3");                                           // convert the tail flag into its eight-byte storage size
    emitter.instruction("sub rax, r9");                                         // exclude the optional tail from the fixed property region
    emitter.instruction("shr rax, 4");                                          // divide the fixed property region by 16 bytes per slot
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the authoritative property count for the loop bound
    crate::abi::emit_symbol_address(emitter, "r8", "_class_gc_desc_ptrs");
    emitter.instruction("mov r9, QWORD PTR [r8 + rcx * 8]");                    // load the per-class property-tag descriptor pointer for this object instance
    emitter.instruction("mov QWORD PTR [rbp - 40], r9");                        // save the descriptor pointer across recursive property traversals
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // initialize the object property index to zero
    emitter.label("__rt_gc_mark_reachable_object_loop");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the current property index after any recursive child traversal
    emitter.instruction("cmp rcx, QWORD PTR [rbp - 24]");                       // have we visited every object property slot?
    emitter.instruction("jae __rt_gc_mark_reachable_object_dynamic");           // visit the dynamic-property hash after fixed slots
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the current object pointer before computing the selected property slot address
    emitter.instruction("mov r8, rcx");                                         // preserve the logical property index while scaling it into a byte offset
    emitter.instruction("imul r8, 16");                                         // scale the property index by 16 bytes per object property slot
    emitter.instruction("add r8, 8");                                           // skip the leading class_id field to reach the selected property slot
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // reload the per-class descriptor pointer for the selected property slot
    emitter.instruction("movzx r9d, BYTE PTR [r9 + rcx]");                      // load the compile-time property tag for the selected object property
    crate::reference_cells::property::emit_conditional_edge(
        emitter, "r9", "rdx", "r8", false,
        "__rt_gc_mark_reachable_object_child", "__rt_gc_mark_reachable_object_next",
    );
    crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::REFERENCE_CELL); // owned property references are cell graph edges
    emitter.instruction("je __rt_gc_mark_reachable_object_child");              // follow the object-to-cell ownership edge
    crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::INDEXED_ARRAY); // is this property statically typed as an indexed array?
    emitter.instruction("je __rt_gc_mark_reachable_object_child");              // yes - recurse into the nested array property payload
    crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::ASSOC_ARRAY); // is this property statically typed as an associative array?
    emitter.instruction("je __rt_gc_mark_reachable_object_child");              // yes - recurse into the nested hash property payload
    crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::OBJECT);     // is this property statically typed as an object?
    emitter.instruction("je __rt_gc_mark_reachable_object_child");              // yes - recurse into the nested object property payload
    crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::CALLABLE);   // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_mark_reachable_callable_tag_576");          // admit callable ownership without admitting scalar tags
    crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::MIXED);      // is this property statically typed as a mixed slot?
    emitter.instruction("jne __rt_gc_mark_reachable_object_next");              // scalar and string properties contribute no refcounted graph edges
    emitter.label("__rt_gc_mark_reachable_callable_tag_576");
    // Mixed properties own a boxed cell; its visitor inspects the runtime payload tag.
    emitter.label("__rt_gc_mark_reachable_object_child");
    proofs::slot(emitter, "object", Some(("x11", "r8", 0)), 0);
    emitter.instruction("mov rax, QWORD PTR [rdx + r8]");                       // load the nested child pointer stored in the selected object property slot
    emitter.instruction("call __rt_gc_mark_reachable");                         // recursively mark the nested object property child reachable
    emitter.label("__rt_gc_mark_reachable_object_next");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the current object property index after any recursive traversal
    emitter.instruction("add rcx, 1");                                          // advance to the next object property slot in this heap node
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // persist the updated object property index for the next traversal iteration
    emitter.instruction("jmp __rt_gc_mark_reachable_object_loop");              // continue traversing object property child pointers

    // -- a reachable object keeps its dynamic-property hash and descendants alive --
    emitter.label("__rt_gc_mark_reachable_object_dynamic");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the object after recursive fixed-slot visits
    emitter.instruction("mov rcx, QWORD PTR [rdx]");                            // read the already-validated runtime class id
    crate::abi::emit_symbol_address(emitter, "r8", "_class_object_dynamic_prop_flags");
    emitter.instruction("cmp QWORD PTR [r8 + rcx * 8], 0");                     // test whether this layout owns a dynamic-property tail
    emitter.instruction("je __rt_gc_mark_reachable_return");                    // fixed-only objects have no extra child
    crate::abi::emit_symbol_address(emitter, "r8", "_class_object_payload_sizes");
    emitter.instruction("mov r8, QWORD PTR [r8 + rcx * 8]");                    // use the declared layout rather than recycled allocation capacity
    proofs::slot(emitter, "dynamic", Some(("x11", "r8", -8)), 0);
    emitter.instruction("mov rax, QWORD PTR [rdx + r8 - 8]");                   // load the owned hash from the final payload word
    emitter.instruction("call __rt_gc_mark_reachable");                         // retain reachability through dynamic properties

    emitter.label("__rt_gc_mark_reachable_return");
    emitter.instruction("leave");                                               // tear down the recursive traversal frame before returning to the caller

    emitter.label("__rt_gc_mark_reachable_done");
    emitter.instruction("ret");                                                 // return after the optional recursive child traversal
}
