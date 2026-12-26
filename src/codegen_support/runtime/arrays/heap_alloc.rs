//! Purpose:
//! Emits the `__rt_heap_alloc`, `__rt_heap_alloc_start` runtime helper assembly for heap alloc.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Heap helpers own allocator metadata, debug accounting, and free-list invariants used by all refcounted runtime values.
//! - Every successful allocation marks its exact payload base in `_heap_live_bases`, allowing
//!   runtime consumers to validate candidate bases without scanning unrelated blocks.

use super::heap_consolidate::{HEAP_BIN_MAX, HEAP_BIN_TABLE_BYTES, HEAP_CONSOLIDATE_REBIN};
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

#[cfg(test)]
mod split_remainder_tests;


/// Emits the `__rt_heap_alloc` runtime helper: a free-list allocator with exact size-class
/// bins and a bump-pointer fallback.
/// Split remainders use the same payload classes as freed blocks, without free accounting.
///
/// Allocation path (ARM64): the exact bin for the payload (≤`HEAP_BIN_MAX` bytes, one pop) →
/// ordered free list (first fit) → bump pointer → split a block from a larger bin →
/// `__rt_heap_consolidate` and retry → fatal. The larger-bin search runs only once the bump end is
/// full, so the hot path never scans bins. The consolidation pass is skipped when
/// `_gc_frees` still equals `_heap_consolidated_frees`: with nothing freed since the previous pass
/// there is nothing to merge, so a heap that stays near full does not walk the heap per allocation.
/// Allocation path (x86_64): identical logic via `emit_heap_alloc_linux_x86_64`.
///
/// Each block carries a 16-byte header `[size:4][refcount:4][kind:8]` before the user pointer.
/// Free blocks reuse the same header layout plus a `next_ptr:8` word for list chaining.
///
/// The small-bin fast path validates every candidate before reuse with the same discipline
/// as the general free list: the header must lie inside the live heap window (else the chain
/// is truncated, since its next link cannot be trusted), and a parked block must be free
/// (`refcount == 0` and no retained `kind`, else it is unlinked as poison). Under `--heap-debug`
/// the same poison is caught loudly at alloc entry by `__rt_heap_debug_validate_free_list`.
///
/// Input: `x0` (ARM) / `rax` (x86_64) = requested payload bytes (minimum 8 enforced).
/// Output: `x0` / `rax` = user pointer (header + 16).
///
/// Updates `_gc_allocs`, `_gc_live`, and `_gc_peak` counters on every allocation.
/// On heap exhaustion, a cdylib call with an active native boundary unwinds
/// with `STATUS_ALLOCATION_FAILURE`; ordinary executables retain the fatal exit.
pub fn emit_heap_alloc(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_heap_alloc_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: heap_alloc (free-list + bump) ---");
    emitter.label_global("__rt_heap_alloc");

    // -- enforce minimum allocation of 8 bytes (free payload needs space for next ptr) --
    emitter.instruction("cmp x0, #8");                                          // is requested size < 8?
    emitter.instruction("b.ge __rt_heap_alloc_start");                          // skip if already >= 8
    emitter.instruction("mov x0, #8");                                          // round up to minimum 8 bytes
    emitter.label("__rt_heap_alloc_start");
    // -- keep every payload 8-byte aligned --
    // The bump path adds the payload size and the 16-byte header straight onto the offset, so a
    // request that is not a multiple of 8 — a persisted string of any odd length — misaligns
    // EVERY block carved after it. Generated code reads those with plain word loads and never
    // notices, but the eval interpreter dereferences the same blocks as `*mut RuntimeCell` and
    // aborts on the alignment check.
    emitter.instruction("add x0, x0, #7");                                      // round the payload up to the next 8-byte boundary
    emitter.instruction("and x0, x0, #0xfffffffffffffff8");                     // clear the low bits so the following block stays aligned
    emitter.instruction("lsr x9, x0, #32");                                     // inspect bits the 32-bit block-size header cannot represent
    emitter.instruction("cbnz x9, __rt_heap_alloc_size_overflow");              // reject unrepresentable payload sizes before truncating metadata

    // -- debug mode: validate the free list before consuming it --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_debug_enabled");
    emitter.instruction("ldr x9, [x9]");                                        // load the heap-debug enabled flag
    emitter.instruction("cbz x9, __rt_heap_alloc_debug_checked");               // skip validation when heap-debug mode is disabled
    emitter.instruction("stp x0, x30, [sp, #-16]!");                            // preserve allocation size and return address across validation
    emitter.instruction("bl __rt_heap_debug_validate_free_list");               // verify the ordered free list before searching it
    emitter.instruction("ldp x0, x30, [sp], #16");                              // restore allocation size and return address after validation
    emitter.label("__rt_heap_alloc_debug_checked");

    // -- an exact size-class bin holds blocks of exactly this payload: pop its head --
    emitter.instruction(&format!("cmp x0, #{}", HEAP_BIN_MAX));                 // does the request have an exact size-class bin?
    emitter.instruction("b.hi __rt_heap_alloc_fl_start");                       // larger requests use the ordered free list
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_small_bins");
    emitter.instruction("add x9, x9, x0");                                      // the head for payload n lives at offset n - 8
    emitter.instruction("sub x9, x9, #8");                                      // x9 = address of this size class's bin head
    emitter.instruction("mov x16, x9");                                         // x16 tracks the previous next-pointer slot while scanning this bin
    emitter.label("__rt_heap_alloc_small_bin_scan");
    emitter.instruction("ldr x10, [x16]");                                      // x10 = current cached block header or null when this bin is exhausted
    emitter.instruction("cbz x10, __rt_heap_alloc_fl_start");                   // an empty bin falls back to the ordered free list
    // -- reject cached entries that escaped the live heap window before dereferencing them --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_heap_buf");
    emitter.instruction("cmp x10, x12");                                        // does the cached block point below the heap buffer base?
    emitter.instruction("b.lo __rt_heap_alloc_small_bin_drop_tail");            // wild pointer: truncate the chain, its next link cannot be trusted
    crate::codegen_support::abi::emit_symbol_address(emitter, "x14", "_heap_off");
    emitter.instruction("ldr x14, [x14]");                                      // load the current heap bump offset before deriving the live heap end
    emitter.instruction("add x14, x12, x14");                                   // x14 = current live heap end
    emitter.instruction("cmp x10, x14");                                        // does the cached block point at or beyond the live heap end?
    emitter.instruction("b.hs __rt_heap_alloc_small_bin_drop_tail");            // wild pointer: truncate the chain past the live heap window
    // -- a parked cached block must be free: refcount 0 and no retained heap kind --
    emitter.instruction("ldr w15, [x10, #4]");                                  // load the cached block refcount from its header
    emitter.instruction("cbnz w15, __rt_heap_alloc_small_bin_unlink_invalid");  // a live refcount marks a poisoned entry, unlink it
    emitter.instruction("ldr x15, [x10, #8]");                                  // load the cached block heap kind from its header
    emitter.instruction("cbnz x15, __rt_heap_alloc_small_bin_unlink_invalid");  // a retained live kind marks a poisoned entry, unlink it
    emitter.instruction("ldr w11, [x10]");                                      // load the cached block payload size before reusing it
    emitter.instruction("cmp x11, #8");                                         // is the cached block large enough to carry allocator metadata?
    emitter.instruction("b.lo __rt_heap_alloc_small_bin_unlink_invalid");       // unlink cached entries with impossible payload sizes
    emitter.instruction("add x15, x10, #16");                                   // x15 = start of this cached block payload
    emitter.instruction("add x15, x15, x11");                                   // x15 = cached block claimed end address
    emitter.instruction("cmp x15, x14");                                        // does the cached block stay inside the live heap window?
    emitter.instruction("b.hi __rt_heap_alloc_small_bin_unlink_invalid");       // unlink cached entries whose recorded size overruns the live heap
    emitter.instruction("cmp x11, x0");                                         // does the cached block satisfy the requested payload size?
    emitter.instruction("b.hs __rt_heap_alloc_small_bin_found");                // yes — reuse this cached block safely
    emitter.instruction("add x16, x10, #16");                                   // advance the previous next-pointer slot to current->next
    emitter.instruction("b __rt_heap_alloc_small_bin_scan");                    // keep searching this bin for a large-enough cached block

    emitter.label("__rt_heap_alloc_small_bin_drop_tail");
    emitter.instruction("str xzr, [x16]");                                      // drop the unreachable tail so no later scan follows the wild pointer
    emitter.instruction("b __rt_heap_alloc_fl_start");                          // this bin is exhausted from the truncation point
    emitter.label("__rt_heap_alloc_small_bin_unlink_invalid");
    emitter.instruction("ldr x15, [x10, #16]");                                 // the poisoned block is in-heap, so its next link is a safe load
    emitter.instruction("str x15, [x16]");                                      // unlink the poisoned block from this size-class chain
    emitter.instruction("b __rt_heap_alloc_small_bin_scan");                    // reload the previous next slot and keep scanning this bin

    emitter.label("__rt_heap_alloc_small_bin_found");
    // -- a reused cached block still has to fit the live memory_limit budget --
    emitter.instruction("add x13, x11, #16");                                   // footprint of the cached block including its header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x14", "_gc_live");
    emitter.instruction("ldr x14, [x14]");                                      // current live bytes before this reuse
    emitter.instruction("add x13, x13, x14");                                   // live bytes after reusing the cached block
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_heap_limit");
    emitter.instruction("ldr x15, [x15]");                                      // configured runtime memory ceiling
    emitter.instruction("cmp x13, x15");                                        // does the reused block fit the live budget?
    emitter.instruction("b.hi __rt_heap_exhausted");                            // no — a freed block cannot bypass memory_limit
    emitter.instruction("ldr x11, [x10, #16]");                                 // x11 = cached_small_block->next within this size class
    emitter.instruction("str x11, [x16]");                                      // unlink the cached block from its segregated small-bin chain
    emitter.instruction("sub x13, x10, x12");                                   // x13 = header offset from the heap base (x12 still holds _heap_buf)
    emitter.instruction("lsr x13, x13, #4");                                    // x13 = 16-byte granule index of the header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_heap_bin_marks");
    emitter.instruction("ldrb w14, [x15, x13]");                                // was this header marked as binned by a guarded free?
    emitter.instruction("cbz w14, __rt_heap_alloc_small_bin_unmarked");         // no — leave the mark table page untouched
    emitter.instruction("strb wzr, [x15, x13]");                                // the block leaves its bin, so it is no longer marked
    emitter.label("__rt_heap_alloc_small_bin_unmarked");
    emitter.instruction("mov w13, #1");                                         // initial refcount = 1 for the reused block
    emitter.instruction("str w13, [x10, #4]");                                  // restore the live refcount in the reused header
    emitter.instruction("str xzr, [x10, #8]");                                  // reset heap kind to raw until a typed constructor overwrites it
    emitter.instruction("add x0, x10, #16");                                    // return user pointer = header + 16
    emitter.instruction("b __rt_heap_alloc_count");                             // reuse the shared allocation-accounting path

    // -- walk the general free list looking for first-fit block --
    // x0 = requested size, x9 = prev_next_addr, x10 = current block header
    emitter.label("__rt_heap_alloc_fl_start");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_free_list");
    emitter.instruction("ldr x10, [x9]");                                       // x10 = first free block header (0 if empty)

    // -- walk the free list looking for first-fit block --
    emitter.label("__rt_heap_alloc_fl_loop");
    emitter.instruction("cbz x10, __rt_heap_alloc_bump");                       // no free block found, fall through to bump
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_heap_buf");
    emitter.instruction("cmp x10, x12");                                        // reject free-list pointers that point before the heap buffer
    emitter.instruction("b.lo __rt_heap_alloc_fl_drop_tail");                   // drop the rest of a chain once it leaves the heap buffer
    crate::codegen_support::abi::emit_symbol_address(emitter, "x13", "_heap_off");
    emitter.instruction("ldr x13, [x13]");                                      // load the current heap bump offset before deriving the live heap end
    emitter.instruction("add x13, x12, x13");                                   // x13 = current live heap end
    emitter.instruction("cmp x10, x13");                                        // reject free-list pointers at or beyond the live heap end
    emitter.instruction("b.hs __rt_heap_alloc_fl_drop_tail");                   // truncate a chain that has escaped the live heap window
    emitter.instruction("ldr w11, [x10]");                                      // x11 = block size (32-bit, zero-extends)
    emitter.instruction("cmp x11, #8");                                         // is the free block large enough to carry allocator metadata?
    emitter.instruction("b.lo __rt_heap_alloc_fl_unlink_invalid");              // unlink in-heap nodes with impossible payload sizes
    emitter.instruction("ldr w14, [x10, #4]");                                  // load the candidate refcount from the free block header
    emitter.instruction("cbnz w14, __rt_heap_alloc_fl_unlink_invalid");         // live blocks must never be reused through the free list
    emitter.instruction("ldr x14, [x10, #8]");                                  // load the candidate heap kind from the free block header
    emitter.instruction("cbnz x14, __rt_heap_alloc_fl_unlink_invalid");         // free-list blocks must not retain a live heap kind
    emitter.instruction("add x14, x10, #16");                                   // compute the start of this candidate payload
    emitter.instruction("add x14, x14, x11");                                   // compute the candidate block end address
    emitter.instruction("cmp x14, x13");                                        // does the candidate block stay inside the live heap window?
    emitter.instruction("b.hi __rt_heap_alloc_fl_unlink_invalid");              // unlink in-heap nodes whose recorded size overruns live heap
    emitter.instruction("cmp x11, x0");                                         // does this block fit the request?
    emitter.instruction("b.ge __rt_heap_alloc_fl_found");                       // yes — use this block

    // -- advance to next free block --
    emitter.instruction("add x9, x10, #16");                                    // prev_next_addr = &current->next after the 16-byte free-block header
    emitter.instruction("ldr x10, [x10, #16]");                                 // current = current->next
    emitter.instruction("b __rt_heap_alloc_fl_loop");                           // continue searching

    // -- unlink malformed in-heap nodes instead of allocating from stale state --
    emitter.label("__rt_heap_alloc_fl_unlink_invalid");
    emitter.instruction("ldr x12, [x10, #16]");                                 // preserve the next free-list pointer before removing this malformed node
    emitter.instruction("str x12, [x9]");                                       // unlink the malformed in-heap node from the free-list chain
    emitter.instruction("mov x10, x12");                                        // continue scanning from the successor node
    emitter.instruction("b __rt_heap_alloc_fl_loop");                           // keep searching for a valid reusable free block

    // -- truncate chains that have escaped the heap address range --
    emitter.label("__rt_heap_alloc_fl_drop_tail");
    emitter.instruction("str xzr, [x9]");                                       // drop the unreachable tail without dereferencing an out-of-heap pointer
    emitter.instruction("mov x10, xzr");                                        // force the next loop iteration to use bump allocation
    emitter.instruction("b __rt_heap_alloc_fl_loop");                           // restart the loop with the truncated chain

    // -- found a suitable free block, either split it or unlink it whole --
    emitter.label("__rt_heap_alloc_fl_found");
    emitter.instruction("sub x12, x11, x0");                                    // x12 = free block payload minus requested payload
    emitter.instruction("cmp x12, #24");                                        // is there room for a new 16-byte header plus minimum payload?
    emitter.instruction("b.lt __rt_heap_alloc_fl_take_whole");                  // no — consume the whole free block
    // -- a split allocation only keeps the requested payload live, but still owes its header --
    emitter.instruction("add x13, x0, #16");                                    // footprint of the requested block including its header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x14", "_gc_live");
    emitter.instruction("ldr x14, [x14]");                                      // current live bytes before this reuse
    emitter.instruction("add x13, x13, x14");                                   // live bytes after splitting the free block
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_heap_limit");
    emitter.instruction("ldr x15, [x15]");                                      // configured runtime memory ceiling
    emitter.instruction("cmp x13, x15");                                        // does the split allocation fit the live budget?
    emitter.instruction("b.hi __rt_heap_exhausted");                            // no — free blocks cannot bypass memory_limit
    emitter.instruction("add x13, x10, x0");                                    // x13 = current header + requested payload
    emitter.instruction("add x13, x13, #16");                                   // x13 = split remainder header address
    emitter.instruction("sub x12, x12, #16");                                   // x12 = remainder payload size after carving out a new header
    emitter.instruction("str w12, [x13]");                                      // write split remainder size into its header
    emitter.instruction("str wzr, [x13, #4]");                                  // free remainder keeps refcount cleared while on the free list
    emitter.instruction("str xzr, [x13, #8]");                                  // free remainder has no heap kind while on the free list
    emitter.instruction("ldr x14, [x10, #16]");                                 // x14 = current->next before splitting
    emitter.instruction(&format!("cmp x12, #{}", HEAP_BIN_MAX));                // binned split payloads go to their exact size class
    emitter.instruction("b.hi __rt_heap_alloc_split_large");                    // retain ordered-list placement for larger remainders
    emitter.instruction("str x14, [x9]");                                       // unlink the allocated block before publishing its remainder in one bin
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_heap_small_bins");
    emitter.instruction("add x15, x15, x12");                                   // the head for payload n lives at offset n - 8
    emitter.instruction("sub x15, x15, #8");                                    // address the remainder's size-class head
    emitter.instruction("ldr x14, [x15]");                                      // preserve the old small-bin chain
    emitter.instruction("str x14, [x13, #16]");                                 // link the remainder only into its size class
    emitter.instruction("str x13, [x15]");                                      // publish the free remainder without altering live or free counters
    emitter.instruction("b __rt_heap_alloc_split_linked");                      // finish the original allocation through common accounting
    emitter.label("__rt_heap_alloc_split_large");
    emitter.instruction("str x14, [x13, #16]");                                 // remainder->next = current->next
    emitter.instruction("str x13, [x9]");                                       // prev->next = remainder header
    emitter.label("__rt_heap_alloc_split_linked");
    emitter.instruction("str w0, [x10]");                                       // shrink allocated block header size to the requested payload
    emitter.instruction("mov w13, #1");                                         // initial refcount = 1
    emitter.instruction("str w13, [x10, #4]");                                  // reset refcount in reused header
    emitter.instruction("str xzr, [x10, #8]");                                  // reset heap kind to raw until a typed constructor overwrites it
    emitter.instruction("add x0, x10, #16");                                    // return user pointer = header + 16
    emitter.instruction("b __rt_heap_alloc_count");                             // count allocation and return

    emitter.label("__rt_heap_alloc_fl_take_whole");
    // -- consuming the whole block makes its full payload live, so charge that size --
    emitter.instruction("add x13, x11, #16");                                   // footprint of the whole reused block including its header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x14", "_gc_live");
    emitter.instruction("ldr x14, [x14]");                                      // current live bytes before this reuse
    emitter.instruction("add x13, x13, x14");                                   // live bytes after taking the whole block
    crate::codegen_support::abi::emit_symbol_address(emitter, "x15", "_heap_limit");
    emitter.instruction("ldr x15, [x15]");                                      // configured runtime memory ceiling
    emitter.instruction("cmp x13, x15");                                        // does the whole-block allocation fit the live budget?
    emitter.instruction("b.hi __rt_heap_exhausted");                            // no — free blocks cannot bypass memory_limit
    emitter.instruction("ldr x12, [x10, #16]");                                 // x12 = current->next (rest of list)
    emitter.instruction("str x12, [x9]");                                       // prev->next = current->next (unlink current)
    emitter.instruction("mov w13, #1");                                         // initial refcount = 1
    emitter.instruction("str w13, [x10, #4]");                                  // reset refcount in reused header
    emitter.instruction("str xzr, [x10, #8]");                                  // reset heap kind to raw until a typed constructor overwrites it
    emitter.instruction("add x0, x10, #16");                                    // return user pointer = header + 16

    emitter.label("__rt_heap_alloc_count");
    super::heap_live_bases::emit_update(emitter, true);
    // -- a reused address must not inherit a pointer or entry position --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_heap_buf");
    emitter.instruction("sub x13, x0, x12");                                    // heap-relative payload offset
    emitter.instruction("lsr x13, x13, #4");                                    // 16-byte granule index
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", super::array_cursor::CURSOR_TABLE);
    emitter.instruction("str wzr, [x12, x13, lsl #2]");                         // the new block starts rewound
    // -- increment gc_allocs counter --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_gc_allocs");
    emitter.instruction("ldr x13, [x12]");                                      // load current count
    emitter.instruction("add x13, x13, #1");                                    // increment
    emitter.instruction("str x13, [x12]");                                      // store back
    // -- update current/peak live heap footprint --
    emitter.instruction("ldr w14, [x10]");                                      // load the allocated payload size from the finalized header
    emitter.instruction("add x14, x14, #16");                                   // include the 16-byte header in the live-footprint accounting
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_gc_live");
    emitter.instruction("ldr x13, [x12]");                                      // load current live bytes
    emitter.instruction("add x13, x13, x14");                                   // add this block's total footprint to live bytes
    emitter.instruction("str x13, [x12]");                                      // store updated live bytes
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_gc_peak");
    emitter.instruction("ldr x15, [x12]");                                      // load the previous live-byte high watermark
    emitter.instruction("cmp x13, x15");                                        // did this allocation raise the live-byte peak?
    emitter.instruction("csel x15, x13, x15, hi");                              // keep the larger of current live bytes and the previous peak
    emitter.instruction("str x15, [x12]");                                      // store the updated peak-live-bytes counter
    emitter.instruction("ret");                                                 // return to caller

    // -- no free block found, bump allocate with header --
    emitter.label("__rt_heap_alloc_bump");

    // -- load current heap offset --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_off");
    emitter.instruction("ldr x10, [x9]");                                       // x10 = current heap offset

    // -- arena position check: offset + 16 + requested <= heap_max --
    emitter.instruction("add x12, x10, x0");                                    // x12 = offset + requested size
    emitter.instruction("add x12, x12, #16");                                   // x12 = offset + requested + header (16 bytes)
    crate::codegen_support::abi::emit_symbol_address(emitter, "x13", "_heap_max");
    emitter.instruction("ldr x13, [x13]");                                      // x13 = reserved arena capacity in bytes
    emitter.instruction("cmp x12, x13");                                        // does the position stay inside the reserved arena (unsigned, so wrapped sizes fail)?
    emitter.instruction("b.hi __rt_heap_alloc_larger_bin");                     // no — reuse a larger binned block, else coalesce, before giving up

    // -- the live budget is independent of the historical bump position --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x13", "_gc_live");
    emitter.instruction("ldr x13, [x13]");                                      // load current live bytes before the bump allocation
    emitter.instruction("add x13, x13, x0");                                    // add the requested payload
    emitter.instruction("add x13, x13, #16");                                   // include the block header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x14", "_heap_limit");
    emitter.instruction("ldr x14, [x14]");                                      // load the runtime memory ceiling
    emitter.instruction("cmp x13, x14");                                        // does the live footprint fit the runtime ceiling?
    emitter.instruction("b.hi __rt_heap_exhausted");                            // no — the bump position cannot bypass memory_limit

    // -- compute base address of heap buffer --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_heap_buf");

    // -- write header and bump offset --
    emitter.instruction("add x14, x11, x10");                                   // x14 = buf + offset (header location)
    emitter.instruction("str w0, [x14]");                                       // write block size to header (32-bit)
    emitter.instruction("mov w15, #1");                                         // initial refcount = 1
    emitter.instruction("str w15, [x14, #4]");                                  // write refcount to header upper half
    emitter.instruction("str xzr, [x14, #8]");                                  // initialize heap kind to raw until a typed constructor overwrites it
    emitter.instruction("add x10, x10, x0");                                    // advance offset by requested size
    emitter.instruction("add x10, x10, #16");                                   // advance offset by header size
    emitter.instruction("str x10, [x9]");                                       // store updated offset to _heap_off
    emitter.instruction("add x0, x14, #16");                                    // return user pointer = header + 16
    emitter.instruction("mov x10, x14");                                        // reuse the common allocation-accounting path with the new block header pointer
    emitter.instruction("b __rt_heap_alloc_count");                             // count alloc/live/peak stats and return

    // -- no larger binned block fits either: binned blocks never coalesce on their own, so merge
    //    every free block and retry; a pass that changes nothing means the heap really is full --
    emitter.label("__rt_heap_alloc_consolidate");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_gc_frees");
    emitter.instruction("ldr x9, [x9]");                                        // x9 = frees so far
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_heap_consolidated_frees");
    emitter.instruction("ldr x10, [x10]");                                      // x10 = frees at the end of the previous pass
    emitter.instruction("cmp x9, x10");                                         // was anything freed since then?
    emitter.instruction("b.eq __rt_heap_exhausted");                            // no — a new pass would merge nothing: the heap is exhausted
    emitter.instruction("stp x0, x30, [sp, #-16]!");                            // preserve the request size and return address across the pass
    emitter.instruction(&format!("mov x0, #{}", HEAP_CONSOLIDATE_REBIN));       // park merged runs back in their bins so the ordered list stays short
    emitter.instruction("bl __rt_heap_consolidate");                            // merge every free block, x1 = whether anything changed
    emitter.instruction("mov x9, x1");                                          // keep the progress flag past the restore
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_gc_frees");
    emitter.instruction("ldr x10, [x10]");                                      // x10 = frees so far
    crate::codegen_support::abi::emit_symbol_address(emitter, "x11", "_heap_consolidated_frees");
    emitter.instruction("str x10, [x11]");                                      // remember them: the next pass is useless until another free
    emitter.instruction("ldp x0, x30, [sp], #16");                              // restore the request size and return address
    emitter.instruction("cbz x9, __rt_heap_exhausted");                         // nothing merged: the heap is exhausted
    emitter.instruction("b __rt_heap_alloc_debug_checked");                     // retry the bins, the rebuilt free list and the bump end

    // -- the bump end is full: try a free block parked in a LARGER bin. Exact bins never split, so
    //    without this a heap whose free memory sits in other size classes would report exhaustion
    //    while it still has room. At most one load per class, and only on this cold path, before
    //    the heap walk of a consolidation pass --
    emitter.label("__rt_heap_alloc_larger_bin");
    emitter.instruction(&format!("cmp x0, #{}", HEAP_BIN_MAX));                 // is there any bin above the request?
    emitter.instruction("b.hs __rt_heap_alloc_consolidate");                    // no — try merging the free blocks
    crate::codegen_support::abi::emit_symbol_address(emitter, "x12", "_heap_buf");
    crate::codegen_support::abi::emit_symbol_address(emitter, "x13", "_heap_off");
    emitter.instruction("ldr x13, [x13]");                                      // load the bump offset
    emitter.instruction("add x13, x12, x13");                                   // x13 = current live heap end
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_small_bins");
    emitter.instruction(&format!("add x15, x9, #{}", HEAP_BIN_TABLE_BYTES));    // x15 = end of the bin-head table
    emitter.instruction("add x9, x9, x0");                                      // x9 = head of the class one step above the request (payload n + 8 at offset n)
    emitter.label("__rt_heap_alloc_larger_bin_loop");
    emitter.instruction("cmp x9, x15");                                         // have all larger bins been searched?
    emitter.instruction("b.hs __rt_heap_alloc_consolidate");                    // no larger block: try merging the free blocks
    emitter.instruction("ldr x10, [x9]");                                       // x10 = this bin's first block
    emitter.instruction("cbz x10, __rt_heap_alloc_larger_bin_next");            // an empty bin, try the next class
    emitter.instruction("cmp x10, x12");                                        // does the head point below the heap?
    emitter.instruction("b.lo __rt_heap_alloc_larger_bin_next");                // a wild head: leave this bin alone
    emitter.instruction("cmp x10, x13");                                        // does the head point past the live heap end?
    emitter.instruction("b.hs __rt_heap_alloc_larger_bin_next");                // a wild head: leave this bin alone
    emitter.instruction("ldr w14, [x10, #4]");                                  // a parked block must have refcount zero
    emitter.instruction("cbnz w14, __rt_heap_alloc_larger_bin_next");           // poison: leave this bin alone
    emitter.instruction("ldr x14, [x10, #8]");                                  // a parked block must have no heap kind
    emitter.instruction("cbnz x14, __rt_heap_alloc_larger_bin_next");           // poison: leave this bin alone
    emitter.instruction("ldr w11, [x10]");                                      // x11 = the parked block payload size
    emitter.instruction("cmp x11, x0");                                         // is it larger than the request?
    emitter.instruction("b.ls __rt_heap_alloc_larger_bin_next");                // a mis-sized block: leave this bin alone
    emitter.instruction("add x14, x10, #16");                                   // x14 = the parked block payload
    emitter.instruction("add x14, x14, x11");                                   // x14 = the parked block end
    emitter.instruction("cmp x14, x13");                                        // does it stay inside the live heap?
    emitter.instruction("b.hi __rt_heap_alloc_larger_bin_next");                // a mis-sized block: leave this bin alone
    emitter.instruction("sub x14, x10, x12");                                   // x14 = header offset from the heap base
    emitter.instruction("lsr x14, x14, #4");                                    // x14 = 16-byte granule index of the header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x16", "_heap_bin_marks");
    emitter.instruction("strb wzr, [x16, x14]");                                // the block leaves its bin, so clear its bin mark
    emitter.instruction("b __rt_heap_alloc_fl_found");                          // split it (the bin head is the unlink slot) or take it whole
    emitter.label("__rt_heap_alloc_larger_bin_next");
    emitter.instruction("add x9, x9, #8");                                      // advance to the next larger class
    emitter.instruction("b __rt_heap_alloc_larger_bin_loop");                   // keep searching

    // -- fatal error: heap memory exhausted --
    // Cross-helper callers use the shared entry; allocator conditionals stay local.
    // CONTRACT: jump here (never call) with the TRIED allocation size in x0; the routine never
    // returns. It reports through `__rt_memory_fatal_report` (php's stdout fatal with location and
    // stack trace, exit 255). A re-entry while that report runs, or a hosted-PHP build, writes the
    // minimal stderr message instead. A recorded cdylib boundary unwinds to its handler instead.
    emitter.label_shared("__rt_heap_allocation_failed");
    emitter.label("__rt_heap_exhausted");
    if emitter.cdylib_boundary {
        crate::codegen_support::abi::emit_symbol_address(
            emitter,
            "x9",
            crate::codegen_support::cdylib::BOUNDARY_ACTIVE,
        );
        emitter.instruction("ldr x9, [x9]");                                    // read whether a native recovery boundary is active
        emitter.instruction("cbz x9, __rt_heap_exhausted_fatal");               // retain executable fatal behavior without a boundary
        crate::codegen_support::abi::emit_store_imm_to_symbol(
            emitter,
            crate::codegen_support::cdylib::BOUNDARY_STATUS,
            0,
            crate::codegen_support::cdylib::STATUS_ALLOCATION_FAILURE as i64,
        );
        crate::codegen_support::abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
        emitter.instruction("b __rt_throw_current");                            // unwind to the cdylib handler with allocation status recorded
        emitter.label("__rt_heap_exhausted_fatal");
    }
    if !emitter.phpext_output {
        // -- the full report, once: a second exhaustion while it runs takes the minimal message --
        crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_fatal_active");
        emitter.instruction("ldr x10, [x9]");                                   // read the re-entry guard
        emitter.instruction("cbnz x10, __rt_heap_exhausted_minimal");           // the report itself ran out of memory: fall back to the bare message
        emitter.instruction("mov x10, #1");                                     // mark the report as running
        emitter.instruction("str x10, [x9]");                                   // publish the guard before anything is written
        emitter.instruction("b __rt_memory_fatal_report");                      // php-shaped report with location and trace (x0 = tried size); never returns
    }
    emitter.label("__rt_heap_exhausted_minimal");
    // Preserve the failed request across the two decimal conversions.
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_fail_request");
    emitter.instruction("str x0, [x9]");                                        // remember the allocation size for the diagnostic
    crate::codegen_support::abi::emit_symbol_address(emitter, "x1", "_heap_fatal_prefix");
    emitter.instruction("mov x0, #2");                                          // fd = stderr
    emitter.instruction(                                                        // PHP's "Allowed memory size of " prefix
        &format!("mov x2, #{}", crate::codegen_support::runtime::data::HEAP_FATAL_PREFIX.len())
    );
    emitter.syscall(4);
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_limit");
    emitter.instruction("ldr x0, [x9]");                                        // heap limit in bytes
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_itoa");
    emitter.instruction("mov x0, #2");                                          // fd = stderr
    emitter.syscall(4);                                                         // write the limit digits
    crate::codegen_support::abi::emit_symbol_address(emitter, "x1", "_heap_fatal_middle");
    emitter.instruction("mov x0, #2");                                          // fd = stderr
    emitter.instruction(                                                        // " bytes exhausted (tried to allocate "
        &format!("mov x2, #{}", crate::codegen_support::runtime::data::HEAP_FATAL_MIDDLE.len())
    );
    emitter.syscall(4);
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_fail_request");
    emitter.instruction("ldr x0, [x9]");                                        // requested allocation size
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_itoa");
    emitter.instruction("mov x0, #2");                                          // fd = stderr
    emitter.syscall(4);                                                         // write the request digits
    crate::codegen_support::abi::emit_symbol_address(emitter, "x1", "_heap_fatal_suffix");
    emitter.instruction("mov x0, #2");                                          // fd = stderr
    emitter.instruction(                                                        // closing location and newline
        &format!("mov x2, #{}", crate::codegen_support::runtime::data::HEAP_FATAL_SUFFIX.len())
    );
    emitter.syscall(4);
    emitter.instruction("mov x0, #255");                                        // PHP fatal exit status
    emitter.syscall(1);

    emitter.label("__rt_heap_alloc_size_overflow");
    emitter.instruction("b __rt_heap_exhausted");                               // report an impossible header size through the established fatal path
}

/// Emits the x86_64 Linux variant of `__rt_heap_alloc`.
///
/// Identical allocation strategy to the ARM64 path but uses System V AMD64 ABI
/// registers (`rax` = size/return, `r8–r15` = temporaries) and Linux syscalls
/// for error reporting (`syscall` instead of `svc #0x80`).
///
/// Header stamping uses `crate::codegen_support::sentinels::X86_64_HEAP_MAGIC_HI32` in the high 32 bits of the kind field
/// to distinguish owned heap blocks from other runtime values.
fn emit_heap_alloc_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: heap_alloc (free-list + bump) ---");
    emitter.label_global("__rt_heap_alloc");

    // -- enforce minimum allocation of 8 bytes (free payload needs space for next ptr) --
    emitter.instruction("cmp rax, 8");                                          // is the requested payload smaller than the minimum reusable block size?
    emitter.instruction("jge __rt_heap_alloc_start");                           // keep the original request when it already satisfies the minimum payload size
    emitter.instruction("mov rax, 8");                                          // round tiny allocations up so free blocks can still carry a next pointer
    emitter.label("__rt_heap_alloc_start");
    // -- keep every payload 8-byte aligned --
    // The bump path adds the payload size and the 16-byte header straight onto the offset, so a
    // request that is not a multiple of 8 — a persisted string of any odd length — misaligns
    // EVERY block carved after it. Generated code reads those with plain word loads and never
    // notices, but the eval interpreter dereferences the same blocks as `*mut RuntimeCell` and
    // aborts on the alignment check.
    emitter.instruction("add rax, 7");                                          // round the payload up to the next 8-byte boundary
    emitter.instruction("and rax, -8");                                         // clear the low bits so the following block stays aligned
    emitter.instruction("mov r10d, 0xffffffff");                                // materialize u32::MAX with zero-extension to a 64-bit comparison operand
    emitter.instruction("cmp rax, r10");                                        // verify the request fits the 32-bit block-size header
    emitter.instruction("ja __rt_heap_alloc_size_overflow");                    // reject before a narrowing metadata store can truncate the size

    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_heap_debug_enabled");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // load the heap-debug enabled flag before consuming cached free-list state
    emitter.instruction("test r8, r8");                                         // is heap-debug validation enabled for this allocation path?
    emitter.instruction("jz __rt_heap_alloc_debug_checked");                    // skip the validator when heap-debug mode is disabled
    emitter.instruction("sub rsp, 16");                                         // reserve one aligned stack slot to preserve the requested allocation size
    emitter.instruction("mov QWORD PTR [rsp], rax");                            // save the requested allocation size across the nested validator call
    emitter.instruction("call __rt_heap_debug_validate_free_list");             // verify the ordered free list and cached small bins before consuming them
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // restore the requested allocation size after the nested validator call
    emitter.instruction("add rsp, 16");                                         // release the temporary validator spill slot
    emitter.label("__rt_heap_alloc_debug_checked");

    // -- an exact size-class bin holds blocks of exactly this payload: pop its head --
    emitter.instruction(&format!("cmp rax, {}", HEAP_BIN_MAX));                 // does the request have an exact size-class bin?
    emitter.instruction("ja __rt_heap_alloc_fl_start");                         // larger payloads use the ordered free list
    crate::codegen_support::abi::emit_symbol_address(emitter, "r9", "_heap_small_bins");
    emitter.instruction("lea r9, [r9 + rax - 8]");                              // r9 = this size class's bin head (payload n at offset n - 8)
    emitter.instruction("mov rcx, r9");                                         // rcx tracks the previous next-pointer slot while scanning this bin
    emitter.label("__rt_heap_alloc_small_bin_scan");
    emitter.instruction("mov r10, QWORD PTR [rcx]");                            // r10 = current cached block header or null when this bin is exhausted
    emitter.instruction("test r10, r10");                                       // did this bin scan run out of cached blocks?
    emitter.instruction("jz __rt_heap_alloc_fl_start");                         // an empty bin falls back to the ordered free list
    // -- reject cached entries that escaped the live heap window before dereferencing them --
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdx", "_heap_buf");
    emitter.instruction("cmp r10, rdx");                                        // does the cached block point below the heap buffer base?
    emitter.instruction("jb __rt_heap_alloc_small_bin_drop_tail");              // wild pointer: truncate the chain, its next link cannot be trusted
    crate::codegen_support::abi::emit_symbol_address(emitter, "rsi", "_heap_off");
    emitter.instruction("mov rsi, QWORD PTR [rsi]");                            // load the current heap bump offset before deriving the live heap end
    emitter.instruction("add rsi, rdx");                                        // rsi = current live heap end
    emitter.instruction("cmp r10, rsi");                                        // does the cached block point at or beyond the live heap end?
    emitter.instruction("jae __rt_heap_alloc_small_bin_drop_tail");             // wild pointer: truncate the chain past the live heap window
    // -- a parked cached block must be free: refcount 0 and no retained heap kind --
    emitter.instruction("mov edx, DWORD PTR [r10 + 4]");                        // load the cached block refcount from its header
    emitter.instruction("test edx, edx");                                       // is the cached block still marked live rather than free?
    emitter.instruction("jnz __rt_heap_alloc_small_bin_unlink_invalid");        // a live refcount marks a poisoned entry, unlink it
    emitter.instruction("mov rdx, QWORD PTR [r10 + 8]");                        // load the cached block heap kind from its header
    emitter.instruction("test rdx, rdx");                                       // does the cached block retain a live heap kind?
    emitter.instruction("jnz __rt_heap_alloc_small_bin_unlink_invalid");        // a retained live kind marks a poisoned entry, unlink it
    emitter.instruction("mov r11d, DWORD PTR [r10]");                           // load the cached block payload size before reusing it
    emitter.instruction("cmp r11, 8");                                          // is the cached block large enough to carry allocator metadata?
    emitter.instruction("jb __rt_heap_alloc_small_bin_unlink_invalid");         // unlink cached entries with impossible payload sizes
    emitter.instruction("lea rdx, [r10 + r11 + 16]");                           // rdx = cached block claimed end address
    emitter.instruction("cmp rdx, rsi");                                        // does the cached block stay inside the live heap window?
    emitter.instruction("ja __rt_heap_alloc_small_bin_unlink_invalid");         // unlink cached entries whose recorded size overruns the live heap
    emitter.instruction("cmp r11, rax");                                        // does the cached block satisfy the requested payload size?
    emitter.instruction("jae __rt_heap_alloc_small_bin_found");                 // yes — reuse this cached block safely
    emitter.instruction("lea rcx, [r10 + 16]");                                 // advance the previous next-pointer slot to current->next
    emitter.instruction("jmp __rt_heap_alloc_small_bin_scan");                  // keep searching this bin for a large-enough cached block

    emitter.label("__rt_heap_alloc_small_bin_drop_tail");
    emitter.instruction("mov QWORD PTR [rcx], 0");                              // drop the unreachable tail so no later scan follows the wild pointer
    emitter.instruction("jmp __rt_heap_alloc_fl_start");                        // this bin is exhausted from the truncation point
    emitter.label("__rt_heap_alloc_small_bin_unlink_invalid");
    emitter.instruction("mov rdx, QWORD PTR [r10 + 16]");                       // the poisoned block is in-heap, so its next link is a safe load
    emitter.instruction("mov QWORD PTR [rcx], rdx");                            // unlink the poisoned block from this size-class chain
    emitter.instruction("jmp __rt_heap_alloc_small_bin_scan");                  // reload the previous next slot and keep scanning this bin

    emitter.label("__rt_heap_alloc_small_bin_found");
    // -- a reused cached block still has to fit the live memory_limit budget --
    emitter.instruction("lea r8, [r11 + 16]");                                  // footprint of the cached block including its header
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdi", "_gc_live");
    emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // current live bytes before this reuse
    emitter.instruction("add r8, rdi");                                         // live bytes after reusing the cached block
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdi", "_heap_limit");
    emitter.instruction("cmp r8, QWORD PTR [rdi]");                             // does the reused block fit the live budget?
    emitter.instruction("ja __rt_heap_exhausted");                              // no — a freed block cannot bypass memory_limit
    emitter.instruction("mov r11, QWORD PTR [r10 + 16]");                       // load the cached block's next pointer within this size class
    emitter.instruction("mov QWORD PTR [rcx], r11");                            // unlink the cached block from its segregated small-bin chain
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdx", "_heap_buf");
    emitter.instruction("mov rcx, r10");                                        // rcx = header address
    emitter.instruction("sub rcx, rdx");                                        // rcx = header offset from the heap base
    emitter.instruction("shr rcx, 4");                                          // rcx = 16-byte granule index of the header
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdx", "_heap_bin_marks");
    emitter.instruction("cmp BYTE PTR [rdx + rcx], 0");                         // was this header marked as binned by a guarded free?
    emitter.instruction("je __rt_heap_alloc_small_bin_unmarked");               // no — leave the mark table page untouched
    emitter.instruction("mov BYTE PTR [rdx + rcx], 0");                         // the block leaves its bin, so it is no longer marked
    emitter.label("__rt_heap_alloc_small_bin_unmarked");
    emitter.instruction("mov DWORD PTR [r10 + 4], 1");                          // restore a live refcount of one in the reused heap header
    emitter.instruction(&format!("mov r11, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(0))); // materialize the x86_64 heap marker while leaving the low kind bits clear
    emitter.instruction("mov QWORD PTR [r10 + 8], r11");                        // stamp the reused heap header as an owned raw heap allocation
    emitter.instruction("lea rax, [r10 + 16]");                                 // return the user payload pointer instead of the internal header address
    emitter.instruction("jmp __rt_heap_alloc_count");                           // reuse the shared allocation-accounting path for cached blocks

    // -- walk the general free list looking for a first-fit block --
    emitter.label("__rt_heap_alloc_fl_start");
    crate::codegen_support::abi::emit_symbol_address(emitter, "r9", "_heap_free_list");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // r10 = current free-list block header or null if the list is empty
    emitter.label("__rt_heap_alloc_fl_loop");
    emitter.instruction("test r10, r10");                                       // did the free-list walk run out of blocks?
    emitter.instruction("jz __rt_heap_alloc_bump");                             // yes — fall back to bump allocation from the heap buffer
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_heap_buf");
    emitter.instruction("cmp r10, r8");                                         // reject free-list pointers that point before the heap buffer
    emitter.instruction("jb __rt_heap_alloc_fl_drop_tail");                     // drop the rest of a chain once it leaves the heap buffer
    crate::codegen_support::abi::emit_symbol_address(emitter, "rcx", "_heap_off");
    emitter.instruction("mov rcx, QWORD PTR [rcx]");                            // load the current heap bump offset before deriving the live heap end
    emitter.instruction("add rcx, r8");                                         // rcx = current live heap end
    emitter.instruction("cmp r10, rcx");                                        // reject free-list pointers at or beyond the live heap end
    emitter.instruction("jae __rt_heap_alloc_fl_drop_tail");                    // truncate a chain that has escaped the live heap window
    emitter.instruction("mov r11d, DWORD PTR [r10]");                           // load this free block payload size from its header
    emitter.instruction("cmp r11, 8");                                          // is the free block large enough to carry allocator metadata?
    emitter.instruction("jb __rt_heap_alloc_fl_unlink_invalid");                // unlink in-heap nodes with impossible payload sizes
    emitter.instruction("mov edx, DWORD PTR [r10 + 4]");                        // load the candidate refcount from the free block header
    emitter.instruction("test edx, edx");                                       // is the candidate still marked live rather than free?
    emitter.instruction("jnz __rt_heap_alloc_fl_unlink_invalid");               // live blocks must never be reused through the free list
    emitter.instruction("mov rdx, QWORD PTR [r10 + 8]");                        // load the candidate heap kind from the free block header
    emitter.instruction("test rdx, rdx");                                       // does this free-list node retain a live heap kind?
    emitter.instruction("jnz __rt_heap_alloc_fl_unlink_invalid");               // free-list blocks must not retain live heap kind metadata
    emitter.instruction("lea rdx, [r10 + r11 + 16]");                           // compute the candidate block end address
    emitter.instruction("cmp rdx, rcx");                                        // does the candidate block stay inside the live heap window?
    emitter.instruction("ja __rt_heap_alloc_fl_unlink_invalid");                // unlink in-heap nodes whose recorded size overruns live heap
    emitter.instruction("cmp r11, rax");                                        // does this free block fit the requested payload size?
    emitter.instruction("jae __rt_heap_alloc_fl_found");                        // yes — reuse this free block
    emitter.instruction("lea r9, [r10 + 16]");                                  // advance prev_next_addr to the current block's next field
    emitter.instruction("mov r10, QWORD PTR [r10 + 16]");                       // move on to the next free block in the ordered list
    emitter.instruction("jmp __rt_heap_alloc_fl_loop");                         // continue searching for a large-enough free block

    // -- unlink malformed in-heap nodes instead of allocating from stale state --
    emitter.label("__rt_heap_alloc_fl_unlink_invalid");
    emitter.instruction("mov rdx, QWORD PTR [r10 + 16]");                       // preserve the next free-list pointer before removing this malformed node
    emitter.instruction("mov QWORD PTR [r9], rdx");                             // unlink the malformed in-heap node from the free-list chain
    emitter.instruction("mov r10, rdx");                                        // continue scanning from the successor node
    emitter.instruction("jmp __rt_heap_alloc_fl_loop");                         // keep searching for a valid reusable free block

    // -- truncate chains that have escaped the heap address range --
    emitter.label("__rt_heap_alloc_fl_drop_tail");
    emitter.instruction("mov QWORD PTR [r9], 0");                               // drop the unreachable tail without dereferencing an out-of-heap pointer
    emitter.instruction("xor r10, r10");                                        // force the next loop iteration to use bump allocation
    emitter.instruction("jmp __rt_heap_alloc_fl_loop");                         // restart the loop with the truncated chain

    // -- found a suitable free block; either split it or consume it whole --
    emitter.label("__rt_heap_alloc_fl_found");
    emitter.instruction("mov rcx, r11");                                        // preserve the matched free block payload size for split calculations
    emitter.instruction("sub rcx, rax");                                        // compute the payload bytes left over after satisfying this allocation
    emitter.instruction("cmp rcx, 24");                                         // is there room for a new 16-byte header plus minimum reusable payload?
    emitter.instruction("jb __rt_heap_alloc_fl_take_whole");                    // no — consume the entire free block instead of creating an unusable tail
    // -- a split allocation only keeps the requested payload live, but still owes its header --
    emitter.instruction("lea r8, [rax + 16]");                                  // footprint of the requested block including its header
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdi", "_gc_live");
    emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // current live bytes before this reuse
    emitter.instruction("add r8, rdi");                                         // live bytes after splitting the free block
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdi", "_heap_limit");
    emitter.instruction("cmp r8, QWORD PTR [rdi]");                             // does the split allocation fit the live budget?
    emitter.instruction("ja __rt_heap_exhausted");                              // no — free blocks cannot bypass memory_limit
    emitter.instruction("lea r8, [r10 + rax + 16]");                            // compute the header address for the split remainder block
    emitter.instruction("sub rcx, 16");                                         // remove the new header size so rcx becomes the remainder payload size
    emitter.instruction("mov DWORD PTR [r8], ecx");                             // write the split remainder payload size into its free-block header
    emitter.instruction("mov DWORD PTR [r8 + 4], 0");                           // free-list blocks keep refcount zero while they remain unowned
    emitter.instruction("mov QWORD PTR [r8 + 8], 0");                           // free-list blocks clear the heap kind until a typed allocation reuses them
    emitter.instruction("mov rdx, QWORD PTR [r10 + 16]");                       // preserve the original successor before rewriting the free-list links
    emitter.instruction(&format!("cmp rcx, {}", HEAP_BIN_MAX));                 // binned split payloads go to their exact size class
    emitter.instruction("ja __rt_heap_alloc_split_large");                      // retain ordered-list placement for larger remainders
    emitter.instruction("mov QWORD PTR [r9], rdx");                             // unlink the allocated block before publishing its remainder in one bin
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_heap_small_bins");
    emitter.instruction("lea r11, [r11 + rcx - 8]");                            // address the remainder's size-class head (payload n at offset n - 8)
    emitter.instruction("mov rdx, QWORD PTR [r11]");                            // preserve the old small-bin chain
    emitter.instruction("mov QWORD PTR [r8 + 16], rdx");                        // link the remainder only into its size class
    emitter.instruction("mov QWORD PTR [r11], r8");                             // publish the free remainder without altering live or free counters
    emitter.instruction("jmp __rt_heap_alloc_split_linked");                    // finish the original allocation through common accounting
    emitter.label("__rt_heap_alloc_split_large");
    emitter.instruction("mov QWORD PTR [r8 + 16], rdx");                        // splice the split remainder to the original successor
    emitter.instruction("mov QWORD PTR [r9], r8");                              // replace the matched free block with the split remainder in the free list
    emitter.label("__rt_heap_alloc_split_linked");
    emitter.instruction("mov DWORD PTR [r10], eax");                            // shrink the reused block header down to the requested payload size
    emitter.instruction("mov DWORD PTR [r10 + 4], 1");                          // restore a live refcount of one in the reused heap header
    emitter.instruction(&format!("mov r8, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(0))); // materialize the x86_64 heap marker for the reused block header
    emitter.instruction("mov QWORD PTR [r10 + 8], r8");                         // stamp the reused block as an owned raw heap allocation
    emitter.instruction("lea rax, [r10 + 16]");                                 // return the user payload pointer for the reused block
    emitter.instruction("jmp __rt_heap_alloc_count");                           // reuse the common allocation-accounting path

    emitter.label("__rt_heap_alloc_fl_take_whole");
    // -- consuming the whole block makes its full payload live, so charge that size --
    emitter.instruction("lea r8, [r11 + 16]");                                  // footprint of the whole reused block including its header
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdi", "_gc_live");
    emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // current live bytes before this reuse
    emitter.instruction("add r8, rdi");                                         // live bytes after taking the whole block
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdi", "_heap_limit");
    emitter.instruction("cmp r8, QWORD PTR [rdi]");                             // does the whole-block allocation fit the live budget?
    emitter.instruction("ja __rt_heap_exhausted");                              // no — free blocks cannot bypass memory_limit
    emitter.instruction("mov rcx, QWORD PTR [r10 + 16]");                       // load the matched free block successor before unlinking it
    emitter.instruction("mov QWORD PTR [r9], rcx");                             // unlink the matched free block from the ordered free list
    emitter.instruction("mov DWORD PTR [r10 + 4], 1");                          // restore a live refcount of one in the reused whole block
    emitter.instruction(&format!("mov r8, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(0))); // materialize the x86_64 heap marker for the reused whole block
    emitter.instruction("mov QWORD PTR [r10 + 8], r8");                         // stamp the whole reused block as an owned raw heap allocation
    emitter.instruction("lea rax, [r10 + 16]");                                 // return the user payload pointer for the reused free block

    emitter.label("__rt_heap_alloc_count");
    super::heap_live_bases::emit_update(emitter, true);
    // -- a reused address must not inherit a pointer or entry position --
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_heap_buf");
    emitter.instruction("mov r9, rax");                                         // payload address
    emitter.instruction("sub r9, r8");                                          // heap-relative payload offset
    emitter.instruction("shr r9, 4");                                           // 16-byte granule index
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", super::array_cursor::CURSOR_TABLE);
    emitter.instruction("mov DWORD PTR [r8 + r9 * 4], 0");                      // the new block starts rewound
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_gc_allocs");
    emitter.instruction("mov r9, QWORD PTR [r8]");                              // load the current allocation counter before recording this heap allocation
    emitter.instruction("add r9, 1");                                           // count the newly allocated or reused heap block
    emitter.instruction("mov QWORD PTR [r8], r9");                              // store the updated allocation counter back into runtime state
    emitter.instruction("mov r11d, DWORD PTR [r10]");                           // load the finalized payload size from the allocated block header
    emitter.instruction("add r11, 16");                                         // include the uniform 16-byte header in the live-footprint accounting
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_gc_live");
    emitter.instruction("mov r9, QWORD PTR [r8]");                              // load the current live-byte count before adding this block footprint
    emitter.instruction("add r9, r11");                                         // add this block's payload-plus-header footprint to the live-byte count
    emitter.instruction("mov QWORD PTR [r8], r9");                              // store the updated live-byte count after the allocation
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_gc_peak");
    emitter.instruction("mov rcx, QWORD PTR [r8]");                             // load the previous live-byte peak watermark before comparing against the new total
    emitter.instruction("cmp r9, rcx");                                         // did this allocation raise the peak live-byte watermark?
    emitter.instruction("cmova rcx, r9");                                       // keep the larger of the current live total and the previous peak watermark
    emitter.instruction("mov QWORD PTR [r8], rcx");                             // store the updated peak live-byte watermark back into runtime state
    emitter.instruction("ret");                                                 // return the owned user payload pointer in rax

    // -- no reusable block found; bump allocate from the heap buffer --
    emitter.label("__rt_heap_alloc_bump");
    crate::codegen_support::abi::emit_symbol_address(emitter, "r9", "_heap_off");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the current bump offset from the heap state
    emitter.instruction("mov rcx, r10");                                        // preserve the current bump offset while computing the tentative allocation end
    emitter.instruction("add rcx, rax");                                        // add the requested payload size to the current bump offset
    emitter.instruction("add rcx, 16");                                         // include the uniform 16-byte header in the tentative allocation end
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_heap_max");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // load the reserved arena capacity in bytes
    emitter.instruction("cmp rcx, r8");                                         // does the position stay inside the reserved arena?
    emitter.instruction("ja __rt_heap_alloc_larger_bin");                       // no — reuse a larger binned block, else coalesce, before giving up
    // -- the live budget is independent of the historical bump position --
    crate::codegen_support::abi::emit_symbol_address(emitter, "rdi", "_gc_live");
    emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // load current live bytes before the bump allocation
    emitter.instruction("add rdi, rax");                                        // add the requested payload
    emitter.instruction("add rdi, 16");                                         // include the block header
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_heap_limit");
    emitter.instruction("cmp rdi, QWORD PTR [r8]");                             // does the live footprint fit the runtime ceiling?
    emitter.instruction("ja __rt_heap_exhausted");                              // no — the bump position cannot bypass memory_limit
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_heap_buf");
    emitter.instruction("lea r10, [r11 + r10]");                                // compute the new block header address inside the heap buffer
    emitter.instruction("mov DWORD PTR [r10], eax");                            // write the requested payload size into the new block header
    emitter.instruction("mov DWORD PTR [r10 + 4], 1");                          // initialize the new block refcount to one
    emitter.instruction(&format!("mov r8, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(0))); // materialize the x86_64 heap marker for the freshly bumped block
    emitter.instruction("mov QWORD PTR [r10 + 8], r8");                         // stamp the new block as an owned raw heap allocation
    emitter.instruction("mov QWORD PTR [r9], rcx");                             // persist the advanced bump offset after carving out this block
    emitter.instruction("lea rax, [r10 + 16]");                                 // return the user payload pointer instead of the header address
    emitter.instruction("jmp __rt_heap_alloc_count");                           // reuse the shared allocation-accounting path for bumped blocks

    // -- no larger binned block fits either: binned blocks never coalesce on their own, so merge
    //    every free block and retry; a pass that changes nothing means the heap really is full --
    emitter.label("__rt_heap_alloc_consolidate");
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_gc_frees");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // r8 = frees so far
    crate::codegen_support::abi::emit_symbol_address(emitter, "r9", "_heap_consolidated_frees");
    emitter.instruction("cmp r8, QWORD PTR [r9]");                              // was anything freed since the previous pass?
    emitter.instruction("je __rt_heap_exhausted");                              // no — a new pass would merge nothing: the heap is exhausted
    emitter.instruction("sub rsp, 16");                                         // reserve an aligned slot for the request size
    emitter.instruction("mov QWORD PTR [rsp], rax");                            // preserve the request size across the pass
    emitter.instruction(&format!("mov eax, {}", HEAP_CONSOLIDATE_REBIN));       // park merged runs back in their bins so the ordered list stays short
    emitter.instruction("call __rt_heap_consolidate");                          // merge every free block, rdx = whether anything changed
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_gc_frees");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // r8 = frees so far
    crate::codegen_support::abi::emit_symbol_address(emitter, "r9", "_heap_consolidated_frees");
    emitter.instruction("mov QWORD PTR [r9], r8");                              // remember them: the next pass is useless until another free
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // restore the request size
    emitter.instruction("add rsp, 16");                                         // release the spill slot
    emitter.instruction("test rdx, rdx");                                       // did the pass change anything?
    emitter.instruction("jz __rt_heap_exhausted");                              // no — the heap is exhausted
    emitter.instruction("jmp __rt_heap_alloc_debug_checked");                   // retry the bins, the rebuilt free list and the bump end

    // -- the bump end is full: try a free block parked in a LARGER bin (see the AArch64 path) --
    emitter.label("__rt_heap_alloc_larger_bin");
    emitter.instruction(&format!("cmp rax, {}", HEAP_BIN_MAX));                 // is there any bin above the request?
    emitter.instruction("jae __rt_heap_alloc_consolidate");                     // no — try merging the free blocks
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_heap_buf");
    crate::codegen_support::abi::emit_symbol_address(emitter, "rcx", "_heap_off");
    emitter.instruction("mov rcx, QWORD PTR [rcx]");                            // load the bump offset
    emitter.instruction("add rcx, r8");                                         // rcx = current live heap end
    crate::codegen_support::abi::emit_symbol_address(emitter, "r9", "_heap_small_bins");
    emitter.instruction(&format!("lea rsi, [r9 + {}]", HEAP_BIN_TABLE_BYTES));  // rsi = end of the bin-head table
    emitter.instruction("add r9, rax");                                         // r9 = head of the class one step above the request (payload n + 8 at offset n)
    emitter.label("__rt_heap_alloc_larger_bin_loop");
    emitter.instruction("cmp r9, rsi");                                         // have all larger bins been searched?
    emitter.instruction("jae __rt_heap_alloc_consolidate");                     // no larger block: try merging the free blocks
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // r10 = this bin's first block
    emitter.instruction("test r10, r10");                                       // is the bin empty?
    emitter.instruction("jz __rt_heap_alloc_larger_bin_next");                  // yes — try the next class
    emitter.instruction("cmp r10, r8");                                         // does the head point below the heap?
    emitter.instruction("jb __rt_heap_alloc_larger_bin_next");                  // a wild head: leave this bin alone
    emitter.instruction("cmp r10, rcx");                                        // does the head point past the live heap end?
    emitter.instruction("jae __rt_heap_alloc_larger_bin_next");                 // a wild head: leave this bin alone
    emitter.instruction("cmp DWORD PTR [r10 + 4], 0");                          // a parked block must have refcount zero
    emitter.instruction("jne __rt_heap_alloc_larger_bin_next");                 // poison: leave this bin alone
    emitter.instruction("cmp QWORD PTR [r10 + 8], 0");                          // a parked block must have no heap kind
    emitter.instruction("jne __rt_heap_alloc_larger_bin_next");                 // poison: leave this bin alone
    emitter.instruction("mov r11d, DWORD PTR [r10]");                           // r11 = the parked block payload size
    emitter.instruction("cmp r11, rax");                                        // is it larger than the request?
    emitter.instruction("jbe __rt_heap_alloc_larger_bin_next");                 // a mis-sized block: leave this bin alone
    emitter.instruction("lea rdx, [r10 + r11 + 16]");                           // rdx = the parked block end
    emitter.instruction("cmp rdx, rcx");                                        // does it stay inside the live heap?
    emitter.instruction("ja __rt_heap_alloc_larger_bin_next");                  // a mis-sized block: leave this bin alone
    emitter.instruction("mov rdx, r10");                                        // rdx = header address
    emitter.instruction("sub rdx, r8");                                         // rdx = header offset from the heap base
    emitter.instruction("shr rdx, 4");                                          // rdx = 16-byte granule index of the header
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_heap_bin_marks");
    emitter.instruction("mov BYTE PTR [r8 + rdx], 0");                          // the block leaves its bin, so clear its bin mark
    emitter.instruction("jmp __rt_heap_alloc_fl_found");                        // split it (the bin head is the unlink slot) or take it whole
    emitter.label("__rt_heap_alloc_larger_bin_next");
    emitter.instruction("add r9, 8");                                           // advance to the next larger class
    emitter.instruction("jmp __rt_heap_alloc_larger_bin_loop");                 // keep searching

    // -- fatal error: heap memory exhausted --
    // Keep the same non-returning recovery entry on every target.
    // CONTRACT: jump here (never call) with the TRIED allocation size in rax; the routine never
    // returns. See the AArch64 variant for the report/fallback split.
    emitter.label_shared("__rt_heap_allocation_failed");
    emitter.label("__rt_heap_exhausted");
    if emitter.cdylib_boundary {
        crate::codegen_support::abi::emit_symbol_address(
            emitter,
            "r8",
            crate::codegen_support::cdylib::BOUNDARY_ACTIVE,
        );
        emitter.instruction("mov r8, QWORD PTR [r8]");                          // read whether a native recovery boundary is active
        emitter.instruction("test r8, r8");                                     // distinguish cdylib recovery from executable fatal handling
        emitter.instruction("jz __rt_heap_exhausted_fatal");                    // retain executable fatal behavior without a boundary
        emitter.instruction(&format!(                                           // materialize the boundary allocation-failure status
            "mov r8, {}",
            crate::codegen_support::cdylib::STATUS_ALLOCATION_FAILURE
        ));
        crate::codegen_support::abi::emit_store_reg_to_symbol(
            emitter,
            "r8",
            crate::codegen_support::cdylib::BOUNDARY_STATUS,
            0,
        );
        crate::codegen_support::abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
        emitter.instruction("jmp __rt_throw_current");                          // unwind to the cdylib handler with allocation status recorded
        emitter.label("__rt_heap_exhausted_fatal");
    }
    if !emitter.phpext_output {
        // -- the full report, once: a second exhaustion while it runs takes the minimal message --
        crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "r10", "_heap_fatal_active", 0);
        emitter.instruction("test r10, r10");                                   // read the re-entry guard
        emitter.instruction("jnz __rt_heap_exhausted_minimal");                 // the report itself ran out of memory: fall back to the bare message
        emitter.instruction("mov r10, 1");                                      // mark the report as running
        crate::codegen_support::abi::emit_store_reg_to_symbol(emitter, "r10", "_heap_fatal_active", 0); // publish the guard before anything is written
        emitter.instruction("jmp __rt_memory_fatal_report");                    // php-shaped report with location and trace (rax = tried size); never returns
    }
    emitter.label("__rt_heap_exhausted_minimal");
    // Preserve the failed request across the two decimal conversions.
    crate::codegen_support::abi::emit_symbol_address(emitter, "r10", "_heap_fail_request");
    emitter.instruction("mov QWORD PTR [r10], rax");                            // remember the allocation size for the diagnostic
    crate::codegen_support::abi::emit_symbol_address(emitter, "rsi", "_heap_fatal_prefix");
    emitter.instruction("mov edi, 2");                                          // fd = stderr
    emitter.instruction(                                                        // PHP's "Allowed memory size of " prefix
        &format!("mov edx, {}", crate::codegen_support::runtime::data::HEAP_FATAL_PREFIX.len())
    );
    emitter.instruction("mov eax, 1");                                          // Linux write syscall
    emitter.instruction("syscall");                                             // write the prefix bytes
    crate::codegen_support::abi::emit_symbol_address(emitter, "r10", "_heap_limit");
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // heap limit in bytes
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_itoa");
    emitter.instruction("mov rsi, rax");                                        // decimal digits pointer
    emitter.instruction("mov edi, 2");                                          // fd = stderr
    emitter.instruction("mov eax, 1");                                          // Linux write syscall
    emitter.instruction("syscall");                                             // write the limit digits
    crate::codegen_support::abi::emit_symbol_address(emitter, "rsi", "_heap_fatal_middle");
    emitter.instruction("mov edi, 2");                                          // fd = stderr
    emitter.instruction(                                                        // " bytes exhausted (tried to allocate "
        &format!("mov edx, {}", crate::codegen_support::runtime::data::HEAP_FATAL_MIDDLE.len())
    );
    emitter.instruction("mov eax, 1");                                          // Linux write syscall
    emitter.instruction("syscall");                                             // write the middle bytes
    crate::codegen_support::abi::emit_symbol_address(emitter, "r10", "_heap_fail_request");
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // requested allocation size
    crate::codegen_support::abi::emit_call_label(emitter, "__rt_itoa");
    emitter.instruction("mov rsi, rax");                                        // decimal digits pointer
    emitter.instruction("mov edi, 2");                                          // fd = stderr
    emitter.instruction("mov eax, 1");                                          // Linux write syscall
    emitter.instruction("syscall");                                             // write the request digits
    crate::codegen_support::abi::emit_symbol_address(emitter, "rsi", "_heap_fatal_suffix");
    emitter.instruction("mov edi, 2");                                          // fd = stderr
    emitter.instruction(                                                        // closing location and newline
        &format!("mov edx, {}", crate::codegen_support::runtime::data::HEAP_FATAL_SUFFIX.len())
    );
    emitter.instruction("mov eax, 1");                                          // Linux write syscall
    emitter.instruction("syscall");                                             // write the suffix bytes
    emitter.instruction("mov edi, 255");                                        // PHP fatal exit status
    emitter.instruction("mov eax, 231");                                        // Linux exit_group syscall
    emitter.instruction("syscall");                                             // exit with PHP's fatal status

    emitter.label("__rt_heap_alloc_size_overflow");
    emitter.instruction("jmp __rt_heap_exhausted");                             // report an impossible header size through the established fatal path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// Cross-helper allocation failure has an unconditional shared entry on every target.
    #[test]
    fn heap_allocation_failure_shared_entry_keeps_local_branches() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            emitter.dead_strip = true;
            emit_heap_alloc(&mut emitter);
            let internal = emitter.take_internal_labels();
            let asm = emitter.output();
            assert!(asm.contains("__rt_heap_allocation_failed:\n__rt_heap_exhausted:\n"));
            assert!(!internal.contains("__rt_heap_allocation_failed"));
            if target.platform == Platform::MacOS {
                assert!(internal.contains("__rt_heap_exhausted"));
                assert!(asm.contains(".alt_entry __rt_heap_allocation_failed\n"));
            }
            assert!(asm.contains(crate::codegen_support::cdylib::BOUNDARY_STATUS));
            assert!(asm.contains("__rt_throw_current"));
        }
    }

    /// The exhaustion entry sets the re-entry guard before it branches to the php-shaped report,
    /// and a second entry (guard already set) reaches the minimal stderr message on every target.
    #[test]
    fn heap_exhaustion_guards_reentry_before_the_full_report() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_heap_alloc(&mut emitter);
            let asm = emitter.output();
            let entry = asm.find("__rt_heap_exhausted:\n").expect("exhaustion entry");
            let tail = &asm[entry..];
            let guard = tail.find("_heap_fatal_active").expect("re-entry guard");
            let report = tail.find("__rt_memory_fatal_report").expect("full report branch");
            let minimal = tail.find("__rt_heap_exhausted_minimal:\n").expect("minimal fallback");
            assert!(guard < report && report < minimal, "{target:?}");
            assert!(tail[minimal..].contains("_heap_fatal_prefix"), "{target:?}");
        }
    }

    /// Verifies the AArch64 allocator rejects payload sizes that cannot be
    /// represented by its 32-bit block-size header before any metadata write.
    #[test]
    fn aarch64_heap_allocator_guards_32_bit_header_size() {
        let mut emitter = Emitter::new(Target::new(Platform::Linux, Arch::AArch64));
        emit_heap_alloc(&mut emitter);
        let asm = emitter.output();

        assert!(asm.contains("lsr x9, x0, #32\n"));
        assert!(asm.contains("cbnz x9, __rt_heap_alloc_size_overflow\n"));
        assert!(asm.contains("__rt_heap_alloc_size_overflow:\n"));
    }

    /// Verifies the bump path checks arena position against `_heap_max` and the live budget
    /// against `_heap_limit`, so a lowered limit does not reject allocations while free arena
    /// space remains.
    #[test]
    fn bump_path_checks_arena_position_and_live_budget_separately() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_heap_alloc(&mut emitter);
            let asm = emitter.output();
            let bump = asm.find("__rt_heap_alloc_bump").unwrap();
            let section = &asm[bump..];
            assert!(section.contains("_heap_max"), "{name}: position check");
            assert!(section.contains("_gc_live"), "{name}: live-byte check");
            assert!(section.contains("_heap_limit"), "{name}: runtime ceiling check");
        }
    }

    /// Verifies PIC allocators recover through the cdylib boundary instead of exiting.
    #[test]
    fn pic_heap_allocator_routes_exhaustion_to_cdylib_boundary() {
        let mut arm = Emitter::new_cdylib(Target::new(Platform::MacOS, Arch::AArch64));
        emit_heap_alloc(&mut arm);
        let arm_asm = arm.output();
        assert!(arm_asm.contains(crate::codegen_support::cdylib::BOUNDARY_ACTIVE));
        assert!(arm_asm.contains("b __rt_throw_current"));

        let mut x86 = Emitter::new_cdylib(Target::new(Platform::Linux, Arch::X86_64));
        emit_heap_alloc(&mut x86);
        let x86_asm = x86.output();
        assert!(x86_asm.contains(crate::codegen_support::cdylib::BOUNDARY_STATUS));
        assert!(x86_asm.contains("jmp __rt_throw_current"));
    }

    /// Verifies the x86_64 allocator rejects payload sizes that cannot be
    /// represented by its 32-bit block-size header before truncating `rax`.
    #[test]
    fn x86_64_heap_allocator_guards_32_bit_header_size() {
        let mut emitter = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
        emit_heap_alloc(&mut emitter);
        let asm = emitter.output();

        assert!(asm.contains("mov r10d, 0xffffffff\n"));
        assert!(asm.contains("cmp rax, r10\n"));
        assert!(asm.contains("ja __rt_heap_alloc_size_overflow\n"));
        assert!(asm.contains("__rt_heap_alloc_size_overflow:\n"));
    }
}
