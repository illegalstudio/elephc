//! Purpose:
//! Emits the `__rt_gc_collect_cycles`, `__rt_gc_collect_cycles_done` runtime helper assembly for gc collect cycles Linux x86 64.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `elephc::codegen_support::runtime::emitters::emit_runtime()` via `elephc::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - GC helpers must honor cycle-collection suppression, mark bits, and parent/child references without double-releasing values.

use crate::hash_layout;
use crate::Emitter;
use super::gc_candidates::scans;
use super::gc_note_child_ref::{X86_INCOMING_MASK, X86_INCOMING_MAX, X86_INCOMING_SHIFT};

mod edge_cache;

/// Emits the `__rt_gc_collect_cycles` and `__rt_gc_collect_cycles_done` runtime helpers for Linux x86_64.
///
/// Counts heap edges once before root classification, with the previous exact scan
/// retained for saturated incoming counters:
/// - **Clear:** reset incoming counts and marks while preserving storage and the heap marker.
/// - **Count:** accumulate exact incoming counts in kind bits19..30, saturating at4095.
/// - **Roots:** compare owner counts against exact cached counts or a full fallback scan.
/// - **Destructor phase:** pins candidate nodes, runs destructors, and repeats root analysis before reclaiming data.
/// - **Final sweep:** frees still-unreachable nodes through the array, hash, Mixed, and object deep-free helpers.
///
/// Re-entry is guarded by `_gc_collecting`; nested collections are skipped.
///
/// Uses cdecl calling convention; all registers are caller-saved except the frame pointer.
pub fn emit_gc_collect_cycles_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: gc_collect_cycles ---");
    super::gc_host_roots::entry(emitter);
    emitter.label_global("__rt_gc_collect_cycles_explicit");
    super::gc_host_roots::begin(emitter);

    // -- avoid recursive re-entry while the collector is already running --
    emitter.instruction("xor eax, eax");                                        // a nested collection reports zero collected nodes
    crate::abi::emit_symbol_address(emitter, "r8", "_gc_collecting");
    emitter.instruction("mov r9, QWORD PTR [r8]");                              // load the current collector-active flag before starting a new x86_64 collection pass
    emitter.instruction("test r9, r9");                                         // is the collector already running?
    emitter.instruction("jnz __rt_gc_collect_cycles_done");                     // nested collection attempts are ignored to avoid recursive frees
    crate::abi::emit_load_symbol_to_reg(emitter, "r9", "_gc_release_suppressed", 0);
    emitter.instruction("test r9, r9");                                         // inspect whether an enclosing release is still processing children
    emitter.instruction("jnz __rt_gc_collect_cycles_done");                     // defer collection until partially released containers are gone
    crate::abi::emit_symbol_address(emitter, "r8", "_gc_collecting");
    emitter.instruction("mov QWORD PTR [r8], 1");                               // guard nested collection before invoking PHP destructors

    // -- set up a collector frame --
    // Stack layout:
    //   [rbp - 8]  = heap base
    //   [rbp - 16] = initial heap end
    //   [rbp - 24] = outer scan header
    //   [rbp - 32] = current target user pointer
    //   [rbp - 40] = scratch / saved next header
    //   [rbp - 48] = incoming heap-edge count for the current target
    //   [rbp - 56] = collected graph-node count
    //   [rbp - 64] = collected object-cycle count
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving x86_64 collector locals
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame pointer for the x86_64 collector locals
    emitter.instruction("sub rsp, 64");                                         // reserve aligned collector locals, including the result counter
    emitter.instruction("call __rt_gc_collector_begin");                        // start timing this complete collector pass

    // -- refresh heap bounds after destructor callbacks have mutated the graph --
    emitter.label("__rt_gc_collect_cycles_recount");
    crate::abi::emit_call_label(emitter, "__rt_gc_prepare_candidates");
    crate::abi::emit_symbol_address(emitter, "r8", "_heap_buf");
    emitter.instruction("mov QWORD PTR [rbp - 8], r8");                         // save the heap base so every collector pass can restart from the same managed heap window
    crate::abi::emit_symbol_address(emitter, "r9", "_heap_off");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // load the current heap bump offset before capturing the initial heap end
    emitter.instruction("lea r9, [r8 + r9]");                                   // compute the initial heap end from the heap base plus bump offset
    scans::bounds(emitter, ("x9", "x10"), ("r8", "r9"), "collector");
    emitter.instruction("mov QWORD PTR [rbp - 8], r8");                         // retain the selected scan beginning
    emitter.instruction("mov QWORD PTR [rbp - 16], r9");                        // save the initial heap end for all x86_64 metadata, root, and free scans
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // initialize the outer scan pointer to the heap base for the clear pass
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // initialize the collected graph-node count
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // initialize the collected object-cycle count

    // -- pass 1: clear the x86_64 reachable bit while preserving kind + array value_type + heap marker --
    emitter.label("__rt_gc_collect_cycles_clear_loop");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // reload the current heap header scan pointer for the metadata-clear pass
    emitter.instruction("cmp r8, QWORD PTR [rbp - 16]");                        // have we reached the initial heap end for this collection pass?
    emitter.instruction("jae __rt_gc_collect_cycles_cache_init");               // yes - move on once every live block has its transient x86_64 mark cleared
    scans::header(emitter, "x9", "r8", "clear", None);
    emitter.instruction("mov r9d, DWORD PTR [r8]");                             // load this block payload size before advancing to the next heap header
    emitter.instruction("mov r10d, DWORD PTR [r8 + 4]");                        // load this block refcount so free-list blocks can be skipped during metadata clearing
    emitter.instruction("test r10d, r10d");                                     // is this heap block currently live?
    emitter.instruction("jz __rt_gc_collect_cycles_clear_next");                // free-list blocks already keep transient GC metadata cleared
    emitter.instruction("mov r11, QWORD PTR [r8 + 8]");                         // load the full kind word with any stale x86_64 reachable metadata
    emitter.instruction("mov ecx, r11d");                                       // inspect the physical kind without changing persistent string metadata
    emitter.instruction("and ecx, 0xff");                                       // discard header flags before identifying graph nodes
    crate::heap_kind::emit_compare_kind(emitter, "ecx", crate::layout::ARRAY_KIND); // raw buffers and strings never carry incoming graph edges
    emitter.instruction("jb __rt_gc_collect_cycles_clear_next");                // preserve identity flags until the allocation is finally released
    emitter.instruction("mov rcx, 0xffffffff8006ffff");                         // preserve heap marker, storage, completed destructors, and pins while clearing marks
    emitter.instruction("and r11, rcx");                                        // clear the x86_64 transient reachable metadata while preserving kind and value_type bits
    emitter.instruction("or r11, 0x20000");                                     // record membership in the current collection before any destructor allocation
    emitter.instruction("mov QWORD PTR [r8 + 8], r11");                         // persist the cleared x86_64 kind word back into the heap header
    emitter.label("__rt_gc_collect_cycles_clear_next");
    emitter.instruction("add r8, r9");                                          // advance by the current block payload size
    emitter.instruction("add r8, 16");                                          // skip the uniform 16-byte heap header to reach the next block header
    scans::next(emitter, "x9", "r8", "[sp]", "[rbp - 24]", "clear");
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // save the next heap header scan pointer for the following clear iteration
    emitter.instruction("jmp __rt_gc_collect_cycles_clear_loop");               // continue clearing transient metadata across the managed heap window

    // -- count all incoming edges once, preserving the existing source layout walker --
    emitter.label("__rt_gc_collect_cycles_cache_init");
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // a zero candidate selects cache priming for all children
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // initialize the unused fallback total for the first walk
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // begin the shared edge walk at the heap base
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // preserve the source cursor across child enumeration
    emitter.instruction("jmp __rt_gc_collect_cycles_count_loop");               // prime every exact or saturated incoming counter once

    // -- classify roots using cached counts, with exact scans for saturation only --
    emitter.label("__rt_gc_collect_cycles_root_init");
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the heap base before starting the externally rooted node scan
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // restart the outer scan pointer at the heap base
    emitter.label("__rt_gc_collect_cycles_root_loop");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // reload the current candidate heap header for the x86_64 root scan
    emitter.instruction("cmp r8, QWORD PTR [rbp - 16]");                        // have we scanned every block in the initial heap window?
    emitter.instruction("jae __rt_gc_collect_cycles_free_init");                // begin destruction of the still-unreachable graph nodes
    scans::header(emitter, "x9", "r8", "root", None);
    emitter.instruction("mov r9d, DWORD PTR [r8]");                             // load this candidate block payload size before any nested rescans
    emitter.instruction("mov r10d, DWORD PTR [r8 + 4]");                        // load this candidate block refcount from the heap header
    emitter.instruction("test r10d, r10d");                                     // is this candidate block live?
    emitter.instruction("jz __rt_gc_collect_cycles_root_next");                 // free-list blocks cannot be GC roots
    emitter.instruction("mov r11, QWORD PTR [r8 + 8]");                         // load the candidate kind word before deciding whether it participates in cycle collection
    crate::heap_kind::emit_compare_kind(emitter, "r11b", crate::layout::ARRAY_KIND); // strings and raw buffers have no cached incoming-edge field
    emitter.instruction("jb __rt_gc_collect_cycles_root_next");                 // preserve their persistent identity metadata before clearing graph counts
    emitter.instruction("mov rcx, r11");                                        // copy the packed incoming count before clearing it
    emitter.instruction(&format!("shr rcx, {X86_INCOMING_SHIFT}"));             // move the incoming field below the heap marker
    emitter.instruction(&format!("and ecx, {X86_INCOMING_MAX}"));               // retain the exact count or the saturation sentinel
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // preserve this candidate's incoming-edge count
    emitter.instruction(&format!("mov rcx, 0x{:x}", !X86_INCOMING_MASK));       // preserve storage, marks, pins, and the complete ELPH marker
    emitter.instruction("and r11, rcx");                                        // remove transient counts before any destructor callback
    emitter.instruction("mov QWORD PTR [r8 + 8], r11");                         // publish the ordinary header with its reachability intact
    emitter.instruction("test r11, 0x10000");                                   // an already marked node cannot be reclaimed in this pass
    emitter.instruction("jnz __rt_gc_collect_cycles_root_next");                // skip unnecessary classification of a reachable child
    emitter.instruction("mov rcx, r11");                                        // preserve the full kind word while isolating the low-byte heap kind tag
    emitter.instruction("and rcx, 0xff");                                       // isolate the low-byte heap kind tag for candidate dispatch
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::MIXED_KIND); // is this candidate within the array/hash/object/mixed range?
    emitter.instruction("jbe __rt_gc_collect_cycles_root_known");               // accept existing container candidates
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::CALLABLE_KIND); // callable descriptors own graph captures
    emitter.instruction("je __rt_gc_collect_cycles_root_candidate_ready");      // select callable traversal or ownership dispatch
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::REFERENCE_CELL_KIND); // owned reference cells can have external local aliases
    emitter.instruction("je __rt_gc_collect_cycles_root_candidate_ready");      // compare cell owners against incoming object edges
    emitter.instruction("jmp __rt_gc_collect_cycles_root_next");                // skip non-graph heap kinds
    emitter.label("__rt_gc_collect_cycles_root_known");
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::ARRAY_KIND); // is this candidate an indexed array?
    emitter.instruction("jne __rt_gc_collect_cycles_root_candidate_ready");     // hashes, objects, and mixed boxes remain collector candidates
    emitter.instruction("mov rdx, r11");                                        // preserve the full array kind word while unpacking the runtime array value_type tag
    emitter.instruction("shr rdx, 8");                                          // move the packed array value_type tag into the low bits
    emitter.instruction("and rdx, 0x7f");                                       // isolate the array value_type without the persistent COW flag bit
    crate::emit_compare_array_value_type(emitter, "rdx", crate::REFCOUNTED_VALUE_TAGS.first()); // does this array contain refcounted element payloads?
    emitter.instruction("jb __rt_gc_collect_cycles_root_next");                 // scalar and string arrays cannot participate in heap cycles
    crate::emit_compare_array_value_type(emitter, "rdx", crate::ValueTag::CALLABLE); // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_collect_cycles_x86_64_callable_tag_148");   // admit callable ownership without admitting scalar tags
    crate::emit_compare_array_value_type(emitter, "rdx", crate::REFCOUNTED_VALUE_TAGS.last()); // is the array value_type within the supported refcounted range?
    emitter.instruction("ja __rt_gc_collect_cycles_root_next");                 // unknown array payload tags are ignored by the collector
    emitter.label("__rt_gc_collect_cycles_x86_64_callable_tag_148");
    emitter.label("__rt_gc_collect_cycles_root_candidate_ready");
    emitter.instruction("lea rdx, [r8 + 16]");                                  // compute the current candidate user pointer for the incoming-edge recount
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // save the candidate user pointer across the nested full-heap rescan
    emitter.instruction(                                                        // only a saturated count requires the old full-precision walk
        &format!("cmp QWORD PTR [rbp - 48], {X86_INCOMING_MAX}")
    );
    emitter.instruction("jne __rt_gc_collect_cycles_root_compare");             // non-saturated cached counts are already exact
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // reset the incoming heap-edge count before rescanning the entire heap
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // reload the heap base before starting the nested incoming-edge rescan
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // initialize the nested scan pointer to the heap base

    // -- shared edge walk: prime all counts or exactly recount a saturated candidate --
    emitter.label("__rt_gc_collect_cycles_count_loop");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // reload the current source heap header for the incoming-edge rescan
    emitter.instruction("cmp rdx, QWORD PTR [rbp - 16]");                       // have we finished rescanning the initial heap window?
    emitter.instruction("jae __rt_gc_collect_cycles_count_done");               // yes - compare the candidate refcount against the recounted incoming edges
    scans::header(emitter, "x9", "rdx", "count", None);
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // reload the current candidate user pointer for outgoing-edge comparisons
    emitter.instruction("mov ecx, DWORD PTR [rdx]");                            // load this source block payload size before deciding whether it emits outgoing edges
    emitter.instruction("mov rdi, rcx");                                        // preserve the source block payload size across the outgoing-edge dispatch loops
    emitter.instruction("mov r8d, DWORD PTR [rdx + 4]");                        // load the source block refcount so free-list blocks can be skipped
    emitter.instruction("test r8d, r8d");                                       // is this source block live?
    emitter.instruction("jz __rt_gc_collect_cycles_count_next");                // free blocks contribute no outgoing graph edges
    emitter.instruction("mov r9, QWORD PTR [rdx + 8]");                         // load the source kind word before dispatching on its outgoing edge layout
    emitter.instruction("mov r10, r9");                                         // preserve the full source kind word while isolating the low-byte heap kind tag
    emitter.instruction("and r10, 0xff");                                       // isolate the source heap kind tag for outgoing-edge dispatch
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::ARRAY_KIND); // is this source at least an indexed array?
    emitter.instruction("jb __rt_gc_collect_cycles_count_next");                // strings and raw buffers contribute no outgoing cycle edges
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::MIXED_KIND); // is this source within the array/hash/object/mixed range?
    emitter.instruction("jbe __rt_gc_collect_cycles_count_known");              // accept the existing container kind range
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::CALLABLE_KIND); // callable descriptors own graph captures
    emitter.instruction("je __rt_gc_collect_cycles_count_callable");            // select callable traversal or ownership dispatch
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::REFERENCE_CELL_KIND); // also trace independently owned reference cells
    emitter.instruction("je __rt_gc_collect_cycles_count_reference");           // count the cell's typed payload edge
    emitter.instruction("jmp __rt_gc_collect_cycles_count_next");               // ignore non-graph heap kinds
    emitter.label("__rt_gc_collect_cycles_count_known");
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::ARRAY_KIND); // is the source block an indexed array?
    emitter.instruction("je __rt_gc_collect_cycles_count_array");               // yes - scan array child slots
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::HASH_KIND); // is the source block an associative array / hash?
    emitter.instruction("je __rt_gc_collect_cycles_count_hash");                // yes - scan hash entry child payloads
    crate::heap_kind::emit_compare_kind(emitter, "r10", crate::layout::MIXED_KIND); // is the source block a boxed mixed cell?
    emitter.instruction("je __rt_gc_collect_cycles_count_mixed");               // yes - compare the boxed child pointer against the candidate
    emitter.instruction("jmp __rt_gc_collect_cycles_count_unreachable_object"); // the remaining refcounted heap kind is an object instance
    emitter.label("__rt_gc_collect_cycles_count_callable");
    emitter.instruction("push rdi");                                            // preserve the source payload size across capture traversal
    emitter.instruction("push rsi");                                            // preserve the exact candidate and maintain C-call alignment
    emitter.instruction("lea rdi, [rdx + 16]");                                 // pass the current managed descriptor using the C ABI
    emitter.instruction("mov edx, 2");                                          // a zero candidate selects all-edge incoming cache priming
    emitter.instruction("test rsi, rsi");                                       // distinguish priming from the saturated exact rescan
    emitter.instruction("jz __rt_gc_collect_cycles_callable_count");            // preserve all-edge mode during cache priming
    emitter.instruction("xor edx, edx");                                        // count matching captures for the selected saturated candidate
    emitter.label("__rt_gc_collect_cycles_callable_count");
    emitter.instruction("call __rt_gc_callable_children");                      // include native capture ownership in both incoming count paths
    emitter.instruction("add QWORD PTR [rbp - 48], rax");                       // retain the exact full-width candidate count
    emitter.instruction("pop rsi");                                             // restore the enclosing count walker's selected candidate
    emitter.instruction("pop rdi");                                             // restore the source payload size before advancing its cursor
    emitter.instruction("jmp __rt_gc_collect_cycles_count_next");               // continue from the preserved source cursor
    emitter.label("__rt_gc_collect_cycles_count_reference");
    emitter.instruction("shr r9, 8");                                           // read the cell payload descriptor from its header
    emitter.instruction("and r9d, 0x7f");                                       // discard collector flags and the heap marker
    crate::emit_compare_value_tag(emitter, "r9", crate::REFCOUNTED_VALUE_TAGS.first()); // scalar and string payloads cannot own cyclic graph edges
    emitter.instruction("jb __rt_gc_collect_cycles_count_next");                // skip non-graph cell payloads
    crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::CALLABLE);   // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_collect_cycles_x86_64_callable_tag_198");   // admit callable ownership without admitting scalar tags
    crate::emit_compare_value_tag(emitter, "r9", crate::REFCOUNTED_VALUE_TAGS.last()); // only container and boxed payloads are collector nodes
    emitter.instruction("ja __rt_gc_collect_cycles_count_next");                // ignore resource and callable scalar descriptors
    emitter.label("__rt_gc_collect_cycles_x86_64_callable_tag_198");
    edge_cache::emit_edge(emitter, "QWORD PTR [rdx + 16]", "__rt_gc_collect_cycles_count_next", "reference");
    emitter.instruction("jmp __rt_gc_collect_cycles_count_next");               // continue with the next heap node

    emitter.label("__rt_gc_collect_cycles_count_array");
    emitter.instruction("mov r10, r9");                                         // preserve the full array kind word while unpacking the runtime array value_type tag
    emitter.instruction("shr r10, 8");                                          // move the packed array value_type tag into the low bits
    emitter.instruction("and r10, 0x7f");                                       // isolate the array value_type without the persistent COW flag bit
    crate::emit_compare_array_value_type(emitter, "r10", crate::REFCOUNTED_VALUE_TAGS.first()); // does this array contain refcounted element payloads?
    emitter.instruction("jb __rt_gc_collect_cycles_count_next");                // scalar and string arrays emit no refcounted outgoing edges
    crate::emit_compare_array_value_type(emitter, "r10", crate::ValueTag::CALLABLE); // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_collect_cycles_x86_64_callable_tag_209");   // admit callable ownership without admitting scalar tags
    crate::emit_compare_array_value_type(emitter, "r10", crate::REFCOUNTED_VALUE_TAGS.last()); // is the array value_type within the supported refcounted range?
    emitter.instruction("ja __rt_gc_collect_cycles_count_next");                // unknown array payload tags are ignored by the collector
    emitter.label("__rt_gc_collect_cycles_x86_64_callable_tag_209");
    emitter.instruction("lea r9, [rdx + 16]");                                  // compute the source array user pointer from its heap header
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the source array length before iterating its child slots
    emitter.instruction("xor r11, r11");                                        // initialize the source array index to zero for the incoming-edge comparison loop
    emitter.label("__rt_gc_collect_cycles_count_array_loop");
    emitter.instruction("cmp r11, r10");                                        // have we inspected every child slot in this source array?
    emitter.instruction("jae __rt_gc_collect_cycles_count_next");               // yes - move on to the next source block in the rescan
    emitter.instruction("mov r8, r11");                                         // preserve the logical array index while scaling it into a byte offset
    emitter.instruction("shl r8, 3");                                           // scale the array index by eight bytes per child pointer slot
    emitter.instruction("add r8, 24");                                          // skip the 24-byte array header to reach the selected child slot
    edge_cache::emit_edge(emitter, "QWORD PTR [r9 + r8]", "__rt_gc_collect_cycles_count_array_next", "array");
    emitter.label("__rt_gc_collect_cycles_count_array_next");
    emitter.instruction("add r11, 1");                                          // advance to the next child slot in the source array
    emitter.instruction("jmp __rt_gc_collect_cycles_count_array_loop");         // continue comparing source array children against the current candidate

    emitter.label("__rt_gc_collect_cycles_count_hash");
    emitter.instruction("lea r9, [rdx + 16]");                                  // compute the source hash user pointer from its heap header
    emitter.instruction("mov r10, QWORD PTR [r9 + 8]");                         // load the source hash capacity before iterating its entry slots
    emitter.instruction("xor r11, r11");                                        // initialize the source hash slot index to zero for the incoming-edge rescan
    emitter.label("__rt_gc_collect_cycles_count_hash_loop");
    emitter.instruction("cmp r11, r10");                                        // have we inspected every hash entry slot?
    emitter.instruction("jae __rt_gc_collect_cycles_count_next");               // yes - move on to the next source block in the rescan
    hash_layout::emit_entry_address(emitter, "r8", "r9", "r11");
    emitter.instruction("cmp QWORD PTR [r8], 1");                               // is this hash entry occupied?
    emitter.instruction("jne __rt_gc_collect_cycles_count_hash_next");          // skip empty and tombstone entries that carry no outgoing edge
    emitter.instruction("mov rax, QWORD PTR [r8 + 40]");                        // load the runtime value_tag stored for this hash entry
    crate::emit_compare_array_value_type(emitter, "rax", crate::REFCOUNTED_VALUE_TAGS.first()); // does this hash entry hold a heap-backed child?
    emitter.instruction("jb __rt_gc_collect_cycles_count_hash_next");           // scalar and string entries contribute no incoming edge to the candidate
    crate::emit_compare_array_value_type(emitter, "rax", crate::ValueTag::REFERENCE_CELL); // is this entry a member of a PHP reference set?
    emitter.instruction("je __rt_gc_collect_cycles_count_hash_child");          // managed reference cells are ordinary graph edges
    crate::emit_compare_array_value_type(emitter, "rax", crate::ValueTag::CALLABLE); // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_collect_cycles_x86_64_callable_tag_240");   // admit callable ownership without admitting scalar tags
    crate::emit_compare_array_value_type(emitter, "rax", crate::REFCOUNTED_VALUE_TAGS.last()); // is the runtime value layout within the supported heap-backed range?
    emitter.instruction("ja __rt_gc_collect_cycles_count_hash_next");           // unknown runtime tags are ignored by the collector
    emitter.label("__rt_gc_collect_cycles_x86_64_callable_tag_240");
    emitter.label("__rt_gc_collect_cycles_count_hash_child");
    edge_cache::emit_edge(emitter, "QWORD PTR [r8 + 24]", "__rt_gc_collect_cycles_count_hash_next", "hash");
    emitter.label("__rt_gc_collect_cycles_count_hash_next");
    emitter.instruction("add r11, 1");                                          // advance to the next hash entry slot in the source table
    emitter.instruction("jmp __rt_gc_collect_cycles_count_hash_loop");          // continue comparing source hash children against the current candidate

    emitter.label("__rt_gc_collect_cycles_count_mixed");
    emitter.instruction("lea r9, [rdx + 16]");                                  // compute the source mixed-box user pointer from its heap header
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the boxed mixed runtime value_tag before comparing the boxed child pointer
    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::RESOURCE);
    emitter.instruction("je __rt_gc_collect_cycles_count_resource");            // include PHP cells retained by an eval handle
    crate::emit_compare_value_tag(emitter, "r10", crate::REFCOUNTED_VALUE_TAGS.first()); // does this boxed mixed value hold a heap-backed child?
    emitter.instruction("jb __rt_gc_collect_cycles_count_next");                // scalar, string, and null boxed values contribute no incoming edge
    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::CALLABLE);  // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_collect_cycles_x86_64_callable_tag_253");   // admit callable ownership without admitting scalar tags
    crate::emit_compare_value_tag(emitter, "r10", crate::REFCOUNTED_VALUE_TAGS.last()); // is the boxed runtime tag within the supported heap-backed range?
    emitter.instruction("ja __rt_gc_collect_cycles_count_next");                // unknown boxed runtime tags are ignored by the collector
    emitter.label("__rt_gc_collect_cycles_x86_64_callable_tag_253");
    edge_cache::emit_edge(emitter, "QWORD PTR [r9 + 8]", "__rt_gc_collect_cycles_count_next", "mixed");
    emitter.instruction("jmp __rt_gc_collect_cycles_count_next");               // boxed mixed-child comparison is complete for this source block

    emitter.label("__rt_gc_collect_cycles_count_resource");
    emitter.instruction("push rdi");                                            // preserve the source payload size for heap iteration
    emitter.instruction("push rsi");                                            // preserve the candidate pointer and C-call alignment
    emitter.instruction("mov rdi, r9");                                         // pass the owning box using the C ABI
    emitter.instruction("mov edx, 2");                                          // prime the cache with every outgoing edge
    emitter.instruction("test rsi, rsi");                                       // a nonzero candidate requests a targeted recount
    emitter.instruction("jz __rt_gc_collect_cycles_count_resource_visit");      // keep the all-edge mode when there is no target
    emitter.instruction("xor edx, edx");                                        // count only edges that point to the selected candidate
    emitter.label("__rt_gc_collect_cycles_count_resource_visit");
    crate::abi::emit_call_label(emitter, crate::gc_eval_object_children::RESOURCE_CHILDREN);
    emitter.instruction("add QWORD PTR [rbp - 48], rax");                       // add the matching edges to the candidate total
    emitter.instruction("pop rsi");                                             // restore the candidate for the next source cell
    emitter.instruction("pop rdi");                                             // restore the source payload size used by count_next
    emitter.instruction("jmp __rt_gc_collect_cycles_count_next");               // continue the heap scan after this resource box

    emitter.label("__rt_gc_collect_cycles_count_unreachable_object");
    emitter.instruction("push rdi");                                            // preserve source payload size for heap iteration
    emitter.instruction("push rsi");                                            // preserve the candidate pointer and C-call stack alignment
    emitter.instruction("lea rdi, [rdx + 16]");                                 // pass the owning raw object through the C ABI
    emitter.instruction("test rsi, rsi");                                       // a zero candidate selects all retained eval edges
    emitter.instruction("jne __rt_gc_collect_cycles_eval_exact");               // a saturated root still needs an exact candidate count
    emitter.instruction("call __rt_gc_object_children_count_all");              // cache each borrowed eval-owned child once
    emitter.instruction("jmp __rt_gc_collect_cycles_eval_done");                // resume the same object property traversal
    emitter.label("__rt_gc_collect_cycles_eval_exact");
    emitter.instruction("xor edx, edx");                                        // select incoming-edge counting rather than marking
    emitter.instruction("call __rt_gc_object_children");                        // recount retained receiver edges to the current candidate
    emitter.label("__rt_gc_collect_cycles_eval_done");
    emitter.instruction("add QWORD PTR [rbp - 48], rax");                       // add the callback-owned edges to the candidate total
    emitter.instruction("pop rsi");                                             // restore the candidate used by the fixed-property scan
    emitter.instruction("pop rdi");                                             // restore source payload size used by count_next
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // recover the current source header after callback clobbers
    scans::header(emitter, "x9", "rdx", "count_object", None);
    emitter.instruction("lea r9, [rdx + 16]");                                  // compute the source object user pointer from its heap header
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the runtime class_id stored at the start of the source object payload
    crate::abi::emit_symbol_address(emitter, "r11", "_class_gc_desc_count");
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // load the number of emitted class GC descriptors for bounds checking
    emitter.instruction("cmp r10, r11");                                        // is the runtime class_id within the emitted descriptor table range?
    emitter.instruction("jae __rt_gc_collect_cycles_count_next");               // invalid class ids contribute no traversable property metadata
    crate::abi::emit_symbol_address(emitter, "r11", "_class_object_payload_sizes");
    emitter.instruction("mov rax, QWORD PTR [r11 + r10 * 8]");                  // load the class-declared payload size, not reused heap capacity
    crate::abi::emit_symbol_address(emitter, "r11", "_class_object_dynamic_prop_flags");
    emitter.instruction("mov rcx, QWORD PTR [r11 + r10 * 8]");                  // load whether the layout includes a dynamic-property tail
    emitter.instruction("sub rax, 8");                                          // subtract the leading class_id field
    emitter.instruction("shl rcx, 3");                                          // convert the tail flag into its eight-byte storage size
    emitter.instruction("sub rax, rcx");                                        // exclude the optional tail from the fixed property region
    emitter.instruction("shr rax, 4");                                          // divide the fixed property region by 16 bytes per slot
    crate::abi::emit_symbol_address(emitter, "r11", "_class_gc_desc_ptrs");
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // load the per-class property-tag descriptor pointer for the source object
    emitter.instruction("xor r10, r10");                                        // initialize the source object property index to zero for the incoming-edge scan
    emitter.label("__rt_gc_collect_cycles_count_object_loop");
    emitter.instruction("cmp r10, rax");                                        // have we inspected every property slot in this source object?
    emitter.instruction("jae __rt_gc_collect_cycles_count_object_dynamic");     // include the dynamic-property hash after declared slots
    emitter.instruction("movzx ecx, BYTE PTR [r11 + r10]");                     // load the compile-time property tag for the selected source object property
    emitter.instruction("mov r8, r10");                                         // preserve the logical property index while scaling it into a byte offset
    emitter.instruction("imul r8, 16");                                         // scale the property index by 16 bytes per object property slot
    emitter.instruction("add r8, 8");                                           // skip the leading class_id field to reach the selected property slot
    crate::reference_cells::property::emit_conditional_edge(
        emitter, "rcx", "r9", "r8", false,
        "__rt_gc_collect_cycles_count_object_child", "__rt_gc_collect_cycles_count_object_next",
    );
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::REFERENCE_CELL); // owned property references point to independent graph nodes
    emitter.instruction("je __rt_gc_collect_cycles_count_object_child");        // count the object-to-cell ownership edge
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::INDEXED_ARRAY); // is this property statically typed as an indexed array?
    emitter.instruction("je __rt_gc_collect_cycles_count_object_child");        // yes - compare the direct property child pointer against the current candidate
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::ASSOC_ARRAY); // is this property statically typed as an associative array?
    emitter.instruction("je __rt_gc_collect_cycles_count_object_child");        // yes - compare the direct property child pointer against the current candidate
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::OBJECT);    // is this property statically typed as an object?
    emitter.instruction("je __rt_gc_collect_cycles_count_object_child");        // yes - compare the direct property child pointer against the current candidate
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::CALLABLE);  // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_collect_cycles_x86_64_callable_tag_307");   // admit callable ownership without admitting scalar tags
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::MIXED);     // is this property statically typed as a mixed slot?
    emitter.instruction("jne __rt_gc_collect_cycles_count_object_next");        // scalar and string properties contribute no incoming heap edges
    emitter.label("__rt_gc_collect_cycles_x86_64_callable_tag_307");
    // Mixed properties own a boxed cell; its visitor inspects the runtime payload tag.
    emitter.label("__rt_gc_collect_cycles_count_object_child");
    edge_cache::emit_edge(emitter, "QWORD PTR [r9 + r8]", "__rt_gc_collect_cycles_count_object_next", "property");
    emitter.label("__rt_gc_collect_cycles_count_object_next");
    emitter.instruction("add r10, 1");                                          // advance to the next object property slot in the source object
    emitter.instruction("jmp __rt_gc_collect_cycles_count_object_loop");        // continue comparing source object property children against the candidate

    emitter.label("__rt_gc_collect_cycles_count_object_dynamic");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // reload the validated class id of the source object
    crate::abi::emit_symbol_address(emitter, "r11", "_class_object_dynamic_prop_flags");
    emitter.instruction("cmp QWORD PTR [r11 + r10 * 8], 0");                    // check whether the declared layout includes a dynamic-property hash
    emitter.instruction("je __rt_gc_collect_cycles_count_next");                // objects without a tail contribute no additional heap edge
    crate::abi::emit_symbol_address(emitter, "r11", "_class_object_payload_sizes");
    emitter.instruction("mov rcx, QWORD PTR [r11 + r10 * 8]");                  // locate the dynamic tail within the declared object payload
    edge_cache::emit_edge(emitter, "QWORD PTR [r9 + rcx - 8]", "__rt_gc_collect_cycles_count_next", "dynamic_tail");

    emitter.label("__rt_gc_collect_cycles_count_next");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // reload the current source heap header after any nested child scans
    scans::header(emitter, "x9", "rdx", "count_next", None);
    emitter.instruction("add rdx, rdi");                                        // advance by the preserved source block payload size to reach the next header candidate
    emitter.instruction("add rdx, 16");                                         // skip the uniform 16-byte heap header to reach the next source block header
    scans::next(emitter, "x9", "rdx", "[sp]", "[rbp - 40]", "count");
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // persist the next source heap header for the incoming-edge rescan loop
    emitter.instruction("jmp __rt_gc_collect_cycles_count_loop");               // continue rescanning heap edges into the current candidate node

    emitter.label("__rt_gc_collect_cycles_count_done");
    emitter.instruction("cmp QWORD PTR [rbp - 32], 0");                         // distinguish the initial all-edge pass from a fallback scan
    emitter.instruction("je __rt_gc_collect_cycles_root_init");                 // classify roots only after every count has been primed
    emitter.label("__rt_gc_collect_cycles_root_compare");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // reload the current candidate heap header after the nested incoming-edge rescan clobbered caller-saved registers
    scans::header(emitter, "x9", "r8", "root_compare", None);
    emitter.instruction("mov r10d, DWORD PTR [r8 + 4]");                        // reload the candidate refcount after the nested full-heap incoming-edge recount
    emitter.instruction("mov rcx, QWORD PTR [r8 + 8]");                         // inspect the candidate's artificial snapshot owner
    emitter.instruction("shr rcx, 18");                                         // move the snapshot-pin bit into the low bit
    emitter.instruction("and ecx, 1");                                          // isolate the one temporary collector owner
    emitter.instruction("sub r10, rcx");                                        // snapshot pins are not external PHP roots
    super::gc_host_roots::subtract_wrapper(emitter);
    emitter.instruction("cmp r10, QWORD PTR [rbp - 48]");                       // does this candidate still have an external reference beyond heap-internal edges?
    emitter.instruction("jbe __rt_gc_collect_cycles_root_next");                // no - refcount less than or equal to incoming edges means the node is only heap-rooted
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the candidate user pointer before marking it reachable from an external root
    emitter.instruction("call __rt_gc_mark_reachable");                         // recursively mark the externally rooted graph component reachable

    emitter.label("__rt_gc_collect_cycles_root_next");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // reload the current candidate heap header after any nested mark traversal
    scans::header(emitter, "x9", "r8", "root_next", None);
    emitter.instruction("mov r9d, DWORD PTR [r8]");                             // reload the candidate payload size so the outer scan can advance correctly
    emitter.instruction("add r8, r9");                                          // advance by the candidate payload size to the next heap header
    emitter.instruction("add r8, 16");                                          // skip the uniform 16-byte heap header to reach the next outer candidate
    scans::next(emitter, "x9", "r8", "[sp]", "[rbp - 24]", "root");
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // persist the next candidate heap header for the outer root scan
    emitter.instruction("jmp __rt_gc_collect_cycles_root_loop");                // continue looking for externally rooted graph nodes

    // -- run protected destructors and recount, then sweep the final unreachable graph --
    emitter.label("__rt_gc_collect_cycles_free_init");
    super::gc_host_roots::publish(emitter);
    emitter.instruction("call __rt_gc_destructors");                            // run destructors only after pinning all of their candidate data
    emitter.instruction("test rax, rax");                                       // did user code mutate the graph during a destructor pass?
    emitter.instruction("jnz __rt_gc_collect_cycles_recount");                  // re-evaluate real roots before sweeping any candidate
    emitter.instruction("call __rt_gc_weak_observers");                         // retire weak keys while candidate snapshots still protect callbacks
    emitter.instruction("test rax, rax");                                       // callback mutations and new allocations need fresh root analysis
    emitter.instruction("jnz __rt_gc_collect_cycles_recount");                  // finish all observer changes before sweeping
    emitter.instruction("call __rt_gc_unpin_reachable");                        // surviving nodes retain only their actual PHP owners
    crate::abi::emit_symbol_address(emitter, "r8", "_gc_freeing_unreachable");
    emitter.instruction("mov QWORD PTR [r8], 1");                               // suppress child decrements only while sweeping doomed nodes
    emitter.instruction("call __rt_gc_free_begin");                             // start timing graph reclamation separately
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the heap base before starting the unreachable-node free scan
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // restart the outer scan pointer at the heap base for the free pass
    emitter.label("__rt_gc_collect_cycles_free_loop");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // reload the current heap header for the unreachable-node free scan
    emitter.instruction("cmp r8, QWORD PTR [rbp - 16]");                        // have we scanned every block in the initial heap window?
    emitter.instruction("jae __rt_gc_collect_cycles_finish");                   // yes - finish once every initial live block has been checked
    scans::header(emitter, "x9", "r8", "free", Some("__rt_gc_collect_cycles_free_stale"));
    emitter.instruction("mov r9d, DWORD PTR [r8]");                             // load this block payload size before saving the next header across any deep frees
    emitter.instruction("lea r10, [r8 + r9 + 16]");                             // compute the next heap header before freeing the current node can mutate allocator state
    scans::next(emitter, "x9", "r10", "[sp]", "[rbp - 24]", "free");
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save the next heap header so the scan can continue after a deep free
    emitter.instruction("mov r10d, DWORD PTR [r8 + 4]");                        // load this block refcount to skip already-free nodes during the free pass
    emitter.instruction("test r10d, r10d");                                     // is this block still live?
    emitter.instruction("jz __rt_gc_collect_cycles_free_next");                 // free-list blocks are already reclaimed and need no collector action
    emitter.instruction("mov r11, QWORD PTR [r8 + 8]");                         // load the current kind word before deciding whether this block is a collector candidate
    emitter.instruction("mov rcx, r11");                                        // preserve the full kind word while isolating the low-byte heap kind tag
    emitter.instruction("and rcx, 0xff");                                       // isolate the low-byte heap kind tag for free-pass dispatch
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::ARRAY_KIND); // is this block at least an indexed array?
    emitter.instruction("jb __rt_gc_collect_cycles_free_next");                 // strings and raw buffers are outside the cycle collector set
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::MIXED_KIND); // is this block within the array/hash/object/mixed range?
    emitter.instruction("jbe __rt_gc_collect_cycles_free_known");               // accept existing container candidates
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::CALLABLE_KIND); // callable descriptors own graph captures
    emitter.instruction("je __rt_gc_collect_cycles_free_candidate_ready");      // select callable traversal or ownership dispatch
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::REFERENCE_CELL_KIND); // owned reference cells are swept independently
    emitter.instruction("je __rt_gc_collect_cycles_free_candidate_ready");      // apply reachability to the cell node
    emitter.instruction("jmp __rt_gc_collect_cycles_free_next");                // skip non-graph heap kinds
    emitter.label("__rt_gc_collect_cycles_free_known");
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::ARRAY_KIND); // is this block an indexed array?
    emitter.instruction("jne __rt_gc_collect_cycles_free_candidate_ready");     // hashes, objects, and mixed boxes remain collector candidates
    emitter.instruction("mov rdx, r11");                                        // preserve the full array kind word while unpacking the runtime array value_type tag
    emitter.instruction("shr rdx, 8");                                          // move the packed array value_type tag into the low bits
    emitter.instruction("and rdx, 0x7f");                                       // isolate the array value_type without the persistent COW flag bit
    crate::emit_compare_array_value_type(emitter, "rdx", crate::REFCOUNTED_VALUE_TAGS.first()); // does this array contain refcounted element payloads?
    emitter.instruction("jb __rt_gc_collect_cycles_free_next");                 // scalar and string arrays cannot participate in heap cycles
    crate::emit_compare_array_value_type(emitter, "rdx", crate::ValueTag::CALLABLE); // callable slots own descriptors with managed capture graphs
    emitter.instruction("je __rt_gc_collect_cycles_x86_64_callable_tag_406");   // admit callable ownership without admitting scalar tags
    crate::emit_compare_array_value_type(emitter, "rdx", crate::REFCOUNTED_VALUE_TAGS.last()); // is the array value_type within the supported refcounted range?
    emitter.instruction("ja __rt_gc_collect_cycles_free_next");                 // unknown array payload tags are ignored by the collector
    emitter.label("__rt_gc_collect_cycles_x86_64_callable_tag_406");
    emitter.label("__rt_gc_collect_cycles_free_candidate_ready");
    emitter.instruction("test r11, 0x10000");                                   // was this live block marked reachable from an external root during the root pass?
    emitter.instruction("jnz __rt_gc_collect_cycles_free_next");                // yes - reachable graph nodes remain live
    emitter.instruction("add QWORD PTR [rbp - 56], 1");                         // count this unreachable graph node in the explicit result
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::OBJECT_KIND);
    emitter.instruction("je __rt_gc_collect_cycles_free_object_count_x86");     // count object cycles separately from their array payloads
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::THROWABLE_KIND);
    emitter.instruction("je __rt_gc_collect_cycles_free_object_count_x86");     // throwables participate in object cycles
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::CALLABLE_KIND);
    emitter.instruction("jne __rt_gc_collect_cycles_free_object_count_done_x86"); // array and mixed payloads do not add an object cycle
    emitter.label("__rt_gc_collect_cycles_free_object_count_x86");
    emitter.instruction("add QWORD PTR [rbp - 64], 1");                         // count this unreachable object graph node
    emitter.label("__rt_gc_collect_cycles_free_object_count_done_x86");
    emitter.instruction("mov DWORD PTR [r8 + 4], 0");                           // pre-clear the doomed node refcount so back-edges released during deep-free cannot recursively reclaim it again
    emitter.instruction("lea rax, [r8 + 16]");                                  // compute the current user pointer before dispatching to the deep-free helper
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::ARRAY_KIND); // is this unreachable node an indexed array?
    emitter.instruction("je __rt_gc_collect_cycles_free_array");                // yes - deep-free the unreachable array and its child payloads
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::HASH_KIND); // is this unreachable node an associative array / hash?
    emitter.instruction("je __rt_gc_collect_cycles_free_hash");                 // yes - deep-free the unreachable hash and its owned entries
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::MIXED_KIND); // is this unreachable node a boxed mixed cell?
    emitter.instruction("je __rt_gc_collect_cycles_free_mixed");                // yes - deep-free the unreachable mixed box and its boxed child
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::CALLABLE_KIND); // callable descriptors own graph captures
    emitter.instruction("je __rt_gc_collect_cycles_free_callable");             // select callable traversal or ownership dispatch
    crate::heap_kind::emit_compare_kind(emitter, "rcx", crate::layout::REFERENCE_CELL_KIND); // distinguish cell nodes from ordinary object storage
    emitter.instruction("je __rt_gc_collect_cycles_free_reference");            // retire an unreachable cell with its typed payload
    emitter.instruction("call __rt_object_free_deep");                          // deep-free the remaining unreachable object node and its properties
    emitter.instruction("jmp __rt_gc_collect_cycles_free_next");                // continue scanning from the saved next header after freeing the object node
    emitter.label("__rt_gc_collect_cycles_free_array");
    emitter.instruction("call __rt_array_free_deep");                           // deep-free the unreachable array node and its nested payloads
    emitter.instruction("jmp __rt_gc_collect_cycles_free_next");                // continue scanning from the saved next header after freeing the array node
    emitter.label("__rt_gc_collect_cycles_free_hash");
    emitter.instruction("call __rt_hash_free_deep");                            // deep-free the unreachable hash node and its owned entries
    emitter.instruction("jmp __rt_gc_collect_cycles_free_next");                // continue scanning from the saved next header after freeing the hash node
    emitter.label("__rt_gc_collect_cycles_free_mixed");
    emitter.instruction("call __rt_mixed_free_deep");                           // deep-free the unreachable mixed box and its boxed child
    emitter.instruction("jmp __rt_gc_collect_cycles_free_next");                // resume after releasing the Mixed node
    emitter.label("__rt_gc_collect_cycles_free_callable");
    emitter.instruction("call __rt_callable_descriptor_free_deep");             // retire doomed captures through protected final-owner cleanup
    emitter.instruction("jmp __rt_gc_collect_cycles_free_next");                // resume the stable heap or candidate-vector scan
    emitter.label("__rt_gc_collect_cycles_free_reference");
    emitter.instruction("call __rt_reference_cell_free_deep");                  // free the unreachable reference cell without revisiting doomed children

    emitter.label("__rt_gc_collect_cycles_free_next");
    emitter.instruction("jmp __rt_gc_collect_cycles_free_cursor_ready");        // normal entries already saved their successor
    emitter.label("__rt_gc_collect_cycles_free_stale");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // stale identities still occupy one vector slot
    emitter.instruction("add r8, 8");                                           // advance without reading retired storage
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // share successor handling with ordinary entries
    emitter.label("__rt_gc_collect_cycles_free_cursor_ready");
    emitter.instruction("mov r8, QWORD PTR [rbp - 40]");                        // reload the next saved heap header after any deep free mutated allocator state
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // persist the next heap header so the free pass can continue scanning
    emitter.instruction("jmp __rt_gc_collect_cycles_free_loop");                // continue scanning the initial heap window for unreachable graph nodes

    emitter.label("__rt_gc_collect_cycles_finish");
    crate::abi::emit_call_label(emitter, "__rt_gc_finish_candidates");
    emitter.instruction("call __rt_gc_drop_pins");                              // release snapshot chunks without reading reclaimed PHP headers
    crate::abi::emit_store_zero_to_symbol(emitter, "_gc_freeing_unreachable", 0);
    emitter.instruction("call __rt_gc_collector_end");                          // accumulate collector and graph-free phase durations
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // load the reclaimed-node count
    emitter.instruction("mov rdx, QWORD PTR [rbp - 64]");                       // load the object-cycle count
    emitter.instruction("test rdx, rdx");                                       // were any object graph nodes reclaimed?
    emitter.instruction("jz __rt_gc_collect_cycles_use_node_count_x86");        // array-only graphs keep their node count
    emitter.instruction("mov rax, rdx");                                        // PHP reports object cycles, not their array payload nodes
    emitter.label("__rt_gc_collect_cycles_use_node_count_x86");
    emitter.instruction("test rax, rax");                                       // did this pass reclaim any graph nodes?
    emitter.instruction("jz __rt_gc_collect_cycles_stats_done");                // empty passes do not count as productive collector runs
    crate::abi::emit_symbol_address(emitter, "r8", "_gc_runs");
    emitter.instruction("add QWORD PTR [r8], 1");                               // include this productive pass in the run counter
    crate::abi::emit_symbol_address(emitter, "r8", "_gc_collected");
    emitter.instruction("add QWORD PTR [r8], rax");                             // include this pass in the cumulative collected-node count
    emitter.label("__rt_gc_collect_cycles_stats_done");
    super::gc_host_roots::finish(emitter);
    crate::abi::emit_symbol_address(emitter, "r8", "_gc_collecting");
    emitter.instruction("mov QWORD PTR [r8], 0");                               // clear the collector-active flag now that the x86_64 cycle pass is complete
    emitter.instruction("leave");                                               // tear down the x86_64 collector frame before returning to generated code
    emitter.instruction("jmp __rt_gc_rethrow_pending");                         // propagate captured throws only after pins and collector flags are balanced

    emitter.label("__rt_gc_collect_cycles_done");
    super::gc_host_roots::finish(emitter);
    emitter.instruction("ret");                                                 // return immediately when collection is skipped or after a full x86_64 cycle pass
}
