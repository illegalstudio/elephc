//! Purpose:
//! Emits the `__rt_mixed_array_set` runtime helper for writes into boxed Mixed arrays.
//! Mutates JSON-decoded indexed-array and hash payloads reached through Mixed cells.
//!
//! Called from:
//! - `crate::codegen_support::runtime::objects::emit_mixed_array_set()`.
//!
//! Key details:
//! - Normalized int keys use `key_hi = -1`; object appends reserve `key_hi = -2` for null.
//! - The helper consumes the boxed Mixed value pointer when the write succeeds.
//! - A container payload that is null or the in-band null-container sentinel
//!   (`NULL_SENTINEL`, materialized by a missed read forwarded through a ternary merge)
//!   is autovivified as a real PHP array before the keyed write (issues #585/#592).
//! - String, negative, and non-contiguous numeric keys promote indexed payloads to hash storage
//!   via `__rt_mixed_cell_promote_to_hash` (PHP array-key semantics) instead
//!   of dropping the write.
//! - Canonical null and legacy null-container payloads autovivify through the
//!   shared cell helper before any container header is dereferenced.
//! - A string payload (tag 1) takes PHP's string offset write through `__rt_str_offset_set`
//!   and gets the updated string as a new payload; a string key throws `TypeError`.
//! - That write can warn, and a user error handler can then reassign the variable that owns
//!   the cell. The arm retains the cell across the helper and, like php's
//!   `zend_assign_to_string_offset`, abandons the write when its own reference is the last one.
//! - Packed invoker-marker overwrites promote to the shared hash setter to retain caller identity.
//! - Callable payloads are Closure objects, not class-table pointers; rejected writes name them directly.

use crate::codegen_support::abi;
use crate::codegen_support::callable_invoker_args::{
    ARRAY_GLOBAL_REF_CELL_TAG, ARRAY_LOCAL_REF_CELL_TAG, INVOKER_ARG_REF_CELL_TAG,
};
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::data::CLOSURE_CLASS_NAME;
use crate::codegen_support::sentinels::emit_branch_if_null_container;

/// Emits the `__rt_mixed_array_set` runtime helper for writing into boxed Mixed arrays.
///
/// Dispatches to the target-specific implementation. On ARM64 the helper receives
/// arguments via registers `x0`–`x3`; on x86_64 it uses the SysV convention (`rdi`, `rsi`,
/// `rdx`, `rcx`). The key tuple encoding matches `emit_normalized_hash_key`: integer keys
/// use `key_hi = -1`. The helper consumes the boxed Mixed value pointer when the write
/// succeeds, autovivifies writable Mixed null cells, and releases the value if the target
/// pointer is absent or its non-null payload type is incompatible.
pub fn emit_mixed_array_set(emitter: &mut Emitter) {
    emit_string_write_unwind(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_mixed_array_set_x86_64(emitter);
        return;
    }
    emit_mixed_array_set_aarch64(emitter);
}

/// ARM64 implementation of the `__rt_mixed_array_set` runtime helper.
///
/// Input registers:
/// - `x0`: pointer to the target boxed `Mixed` cell (nullable)
/// - `x1`: key low word (array index or normalized hash low word)
/// - `x2`: key high word (integer-key sentinel `0xFFFF_FFFF` or hash high word)
/// - `x3`: pointer to the boxed `Mixed` value being written
///
/// Behavior:
/// - If `x0` is null, the value is released via `__rt_decref_mixed` and the helper returns.
/// - Canonical or legacy container-shaped null payloads autovivify as indexed arrays in place.
/// - Packed overwrites and appends mutate slots directly; all other keys first promote to hash
///   storage, while existing associative arrays call `__rt_hash_set`.
/// - Array capacity is grown via `__rt_array_grow` if the target index exceeds current capacity.
/// - Overwriting an existing slot releases the previous `Mixed` cell.
/// - Extending the logical length zero-fills all gap slots before the written position.
/// - The helper frame is 80 bytes; callee-saved registers `x29`/`x30` are preserved.
fn emit_mixed_array_set_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_array_set ---");
    emitter.label_global("__rt_mixed_array_set");

    // Inputs: x0 = mixed_ptr, x1 = key_lo, x2 = key_hi, x3 = value_mixed_ptr.
    emitter.instruction("sub sp, sp, #80");                                     // reserve frame for inputs, array state, and saved frame registers
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the target Mixed cell
    emitter.instruction("str x1, [sp, #8]");                                    // save key_lo for indexed-array addressing
    emitter.instruction("str x2, [sp, #16]");                                   // save key_hi so integer keys can be distinguished
    emitter.instruction("str x3, [sp, #24]");                                   // save the boxed value consumed by the write
    emitter.instruction("bl __rt_mixed_deref_for_write");                       // follow references and element reference markers to the writable value
    emitter.instruction("str x0, [sp, #0]");                                    // save the concrete receiver for payload publication

    emitter.instruction("cbz x0, __rt_mixed_array_set_drop");                   // non-existent Mixed targets cannot be mutated
    emitter.instruction("ldr x9, [x0]");                                        // load the boxed payload tag
    emitter.instruction("cmp x9, #4");                                          // is the Mixed payload an indexed array?
    emitter.instruction("b.eq __rt_mixed_array_set_indexed");                   // route indexed arrays to slot-based mutation
    emitter.instruction("cmp x9, #5");                                          // is the Mixed payload an associative array?
    emitter.instruction("b.eq __rt_mixed_array_set_assoc");                     // route hash arrays to key-based mutation
    emitter.instruction("cmp x9, #6");                                          // is the Mixed payload an object?
    emitter.instruction("b.eq __rt_mixed_array_set_object");                    // route runtime-managed ArrayAccess objects to offsetSet
    emitter.instruction("cmp x9, #10");                                         // callable payloads are PHP Closure objects
    emitter.instruction("b.eq __rt_mixed_array_set_closure_not_indexable");     // reject the write without interpreting a callable as a class-table object
    emitter.instruction("cmp x9, #8");                                          // is the target a canonical Mixed null?
    emitter.instruction("b.eq __rt_mixed_array_set_autovivify");                // PHP keyed writes autovivify null into an array
    emitter.instruction("cmp x9, #1");                                          // is the Mixed payload a string?
    emitter.instruction("b.eq __rt_mixed_array_set_string");                    // a string takes PHP's string offset write
    emitter.instruction("cmp x9, #15");                                         // tag 15 is a boxed buffer handle
    emitter.instruction("b.eq __rt_mixed_array_set_buffer");                    // element writes go through the buffer descriptor
    emitter.instruction("b __rt_mixed_array_set_drop");                         // non-array Mixed payloads cannot be mutated here
    emitter.label("__rt_mixed_array_set_indexed");
    emitter.instruction("ldr x10, [x0, #8]");                                   // load the indexed-array pointer from the Mixed payload
    emit_branch_if_null_container(emitter, "x10", "x9", "__rt_mixed_array_set_autovivify");
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload key_hi
    emitter.instruction("cmn x11, #1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("b.ne __rt_mixed_array_set_promote");                   // string keys promote the indexed payload to hash storage (PHP semantics)
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the requested integer index
    emitter.instruction("cmp x9, #0");                                          // reject negative indexes before touching storage
    emitter.instruction("b.lt __rt_mixed_array_set_promote");                   // negative integer keys require associative PHP-array storage
    emitter.instruction("ldr x12, [x10]");                                      // inspect the packed array's current logical length
    emitter.instruction("cmp x9, x12");                                         // only overwrites and contiguous appends stay packed
    emitter.instruction("b.hi __rt_mixed_array_set_promote");                   // preserve absent positive keys by promoting sparse writes
    emitter.instruction("ldr x12, [x10, #-8]");                                 // load the packed indexed-array metadata
    emitter.instruction("ubfx x1, x12, #8, #7");                                // pass the source value_type tag to the Mixed conversion helper
    emitter.instruction("mov x0, x10");                                         // pass the indexed array to the Mixed conversion helper
    emitter.instruction("bl __rt_array_to_mixed");                              // split shared arrays and normalize slots before writing Mixed values
    emitter.instruction("str x0, [sp, #32]");                                   // save the unique array pointer
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the target Mixed cell after the helper call
    emitter.instruction("str x0, [x10, #8]");                                   // publish the unique array pointer back into the Mixed cell
    emitter.instruction("ldr x11, [x0]");                                       // load the post-conversion logical length
    emitter.instruction("str x11, [sp, #48]");                                  // preserve the original length for overwrite and extension checks
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the requested integer index
    emitter.instruction("str x9, [sp, #40]");                                   // preserve the target index across growth and release helpers

    emitter.label("__rt_mixed_array_set_grow_check");
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the current unique array pointer
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the target index
    emitter.instruction("ldr x12, [x10, #8]");                                  // load the current capacity
    emitter.instruction("cmp x9, x12");                                         // does the target index fit in the current capacity?
    emitter.instruction("b.lo __rt_mixed_array_set_grow_ready");                // skip growth once the destination slot is addressable
    emitter.instruction("mov x0, x10");                                         // pass the current array pointer to the growth helper
    emitter.instruction("bl __rt_array_grow");                                  // grow the unique array until the target slot fits
    emitter.instruction("str x0, [sp, #32]");                                   // save the possibly reallocated array pointer
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the owning Mixed cell
    emitter.instruction("str x0, [x10, #8]");                                   // publish the grown array pointer back into the Mixed cell
    emitter.instruction("b __rt_mixed_array_set_grow_check");                   // continue growing until the target slot fits

    emitter.label("__rt_mixed_array_set_grow_ready");
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the final array pointer
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the target index
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the original logical length
    emitter.instruction("cmp x9, x11");                                         // does this write overwrite an existing slot?
    emitter.instruction("b.hs __rt_mixed_array_set_skip_release");              // writes past the old end do not replace an existing Mixed cell
    emitter.instruction("add x12, x10, #24");                                   // compute the indexed-array data base
    emitter.instruction("ldr x0, [x12, x9, lsl #3]");                           // load the previous boxed Mixed pointer from the slot
    emitter.instruction("cbz x0, __rt_mixed_array_set_release_slot");           // absent slots contain no persistent reference
    emitter.instruction("ldr x9, [x0]");                                        // inspect the stored boxed tag
    emitter.instruction("cmp x9, #11");                                         // invoker-backed variadic slots must retain caller identity
    emitter.instruction("b.eq __rt_mixed_array_set_promote");                   // share hash_set's ownership-safe invoker writeback
    emitter.instruction(&format!("cmp x9, #{}", ARRAY_GLOBAL_REF_CELL_TAG));    // does the slot own a share of a global reference?
    emitter.instruction("b.eq __rt_mixed_array_set_owned_ref");                 // a plain write goes through it
    emitter.instruction(&format!("cmp x9, #{}", ARRAY_LOCAL_REF_CELL_TAG));     // does the slot own a share of a local reference?
    emitter.instruction("b.eq __rt_mixed_array_set_owned_ref");                 // a plain write goes through it
    emitter.instruction("cmp x9, #7");                                          // recognize a nested Mixed wrapper
    emitter.instruction("b.ne __rt_mixed_array_set_release_slot");              // ordinary values use normal slot replacement
    emitter.instruction("ldr x9, [x0, #16]");                                   // inspect the persistent reference marker
    emitter.instruction("cmp x9, #1");                                          // recognize shared PHP reference storage
    emitter.instruction("b.eq __rt_mixed_array_set_reference");                 // write through the existing reference identity
    emitter.instruction("b __rt_mixed_array_set_release_slot");                 // ordinary boxes are simply replaced
    // -- an element reference marker `{12|13, cell, source_tag}`: `=&` rebinds it, a value goes through --
    emitter.label("__rt_mixed_array_set_owned_ref");
    emitter.instruction("ldr x14, [sp, #24]");                                  // the incoming box
    emitter.instruction("cbz x14, __rt_mixed_array_set_store_through");         // a null box is a plain value
    emitter.instruction("ldr x13, [x14]");                                      // inspect the incoming box's tag
    emitter.instruction(&format!("cmp x13, #{}", INVOKER_ARG_REF_CELL_TAG));    // is the incoming value a reference too?
    emitter.instruction("b.eq __rt_mixed_array_set_release_slot");              // `=&` rebinds: release this slot's share, store the new one
    emitter.instruction(&format!("cmp x13, #{}", ARRAY_GLOBAL_REF_CELL_TAG));   // is the incoming value a global reference?
    emitter.instruction("b.eq __rt_mixed_array_set_release_slot");              // `=&` rebinds: release this slot's share, store the new one
    emitter.instruction(&format!("cmp x13, #{}", ARRAY_LOCAL_REF_CELL_TAG));    // is the incoming value a local reference?
    emitter.instruction("b.eq __rt_mixed_array_set_release_slot");              // `=&` rebinds: release this slot's share, store the new one
    emitter.label("__rt_mixed_array_set_store_through");
    emitter.instruction("str x0, [sp, #56]");                                   // keep the slot's marker for the typed-cell fallback
    emitter.instruction("mov x1, x14");                                         // the incoming box is the value to write through
    emitter.instruction("mov x2, #0");                                          // a box has no high word
    emitter.instruction("mov x3, #7");                                          // runtime value tag 7 = boxed Mixed
    emitter.instruction("bl __rt_ref_marker_store");                            // write the value into the shared reference cell
    emitter.instruction("cbnz x0, __rt_mixed_array_set_done");                  // the slot keeps its marker; nothing else to store
    emitter.instruction("ldr x0, [sp, #56]");                                   // a typed cell: replace the marker as before
    // Publish-before-retire, php's assignment order: the replacement is in the slot before the
    // overwritten cell is released, because that release can run a destructor that writes this
    // same array (and may grow it, freeing the buffer held here). An overwrite never changes the
    // length, so nothing touches the array after the release.
    emitter.label("__rt_mixed_array_set_release_slot");
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the attached array before any destructor can reenter
    emitter.instruction("ldr x9, [sp, #40]");                                   // recover the index after marker inspection
    emitter.instruction("ldr x11, [sp, #24]");                                  // transfer the consumed replacement into the attached slot
    emitter.instruction("add x12, x10, #24");                                   // locate the existing slot while its array remains valid
    emitter.instruction("str x11, [x12, x9, lsl #3]");                          // publish before retiring the previous owner's final reference
    abi::emit_unary_cleanup_preserving_exception(emitter, "__rt_decref_mixed", "x0");
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_throw_current");
    abi::emit_jump(emitter, "__rt_mixed_array_set_done");
    emitter.label("__rt_mixed_array_set_skip_release");

    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the array pointer after the release helper
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the target index after the release helper
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the new boxed Mixed value
    emitter.instruction("add x12, x10, #24");                                   // compute the indexed-array data base for the store
    emitter.instruction("str x0, [x12, x9, lsl #3]");                           // store the new boxed Mixed pointer into the target slot

    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the original logical length for extension checks
    emitter.instruction("cmp x9, x11");                                         // did the write extend beyond the old logical length?
    emitter.instruction("b.lo __rt_mixed_array_set_done");                      // overwrites leave the logical length unchanged
    emitter.instruction("mov x12, x11");                                        // start zero-filling at the old logical end
    emitter.label("__rt_mixed_array_set_extend_loop");
    emitter.instruction("cmp x12, x9");                                         // have all gap slots before the target been initialized?
    emitter.instruction("b.ge __rt_mixed_array_set_store_len");                 // stop once the loop reaches the written slot
    emitter.instruction("add x13, x10, #24");                                   // compute the indexed-array data base for the gap slot
    emitter.instruction("str xzr, [x13, x12, lsl #3]");                         // initialize the gap slot to null
    emitter.instruction("add x12, x12, #1");                                    // advance to the next gap slot
    emitter.instruction("b __rt_mixed_array_set_extend_loop");                  // continue zero-filling until the target slot is reached
    emitter.label("__rt_mixed_array_set_store_len");
    emitter.instruction("add x12, x9, #1");                                     // compute the new logical length
    emitter.instruction("str x12, [x10]");                                      // store the extended logical length
    emitter.instruction("b __rt_mixed_array_set_done");                         // finish after extending the array

    emitter.label("__rt_mixed_array_set_autovivify");
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass the existing null-shaped Mixed cell
    emitter.instruction("bl __rt_mixed_cell_autovivify_array");                 // install a fresh empty indexed array in the cell
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the now-indexed receiver cell
    emitter.instruction("b __rt_mixed_array_set_indexed");                      // apply the original key/value through the normal setter

    emitter.label("__rt_mixed_array_set_promote");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the target Mixed cell for the promotion helper
    emitter.instruction("bl __rt_mixed_cell_promote_to_hash");                  // convert the indexed payload to hash storage in the cell
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the target Mixed cell (now tag 5)
    emitter.instruction("b __rt_mixed_array_set_assoc");                        // finish the write through the associative path

    emitter.label("__rt_mixed_array_set_assoc");
    emitter.instruction("ldr x0, [x0, #8]");                                    // pass the associative payload to its COW boundary
    emitter.instruction("bl __rt_hash_ensure_unique");                          // detach shared hash storage before examining reference slots
    emitter.instruction("ldr x9, [sp, #0]");                                    // recover the concrete owning cell
    emitter.instruction("str x0, [x9, #8]");                                    // publish the unique hash before any keyed write
    emitter.instruction("mov x0, x9");                                          // restore the owning cell for associative dispatch
    emitter.instruction("ldr x10, [x0, #8]");                                   // load the associative-array hash pointer from the Mixed payload
    emit_branch_if_null_container(emitter, "x10", "x9", "__rt_mixed_array_set_autovivify");
    emitter.instruction("mov x0, x10");                                         // look up the existing hash slot before replacement
    emitter.instruction("ldr x1, [sp, #8]");                                    // pass the normalized key low word
    emitter.instruction("ldr x2, [sp, #16]");                                   // pass the normalized key high word
    emitter.instruction("bl __rt_hash_get");                                    // read a borrowed entry and its storage tag
    emitter.instruction("cbz x0, __rt_mixed_array_set_assoc_store");            // new keys use ordinary insertion
    emitter.instruction("cmp x3, #7");                                          // only boxed entries can contain a reference
    emitter.instruction("b.ne __rt_mixed_array_set_assoc_store");               // typed entries use ordinary replacement
    emitter.instruction("mov x0, x1");                                          // inspect the borrowed boxed entry
    emitter.instruction("cbz x0, __rt_mixed_array_set_assoc_store");            // absent slots contain no persistent reference
    emitter.instruction("ldr x9, [x0]");                                        // inspect the stored boxed tag
    emitter.instruction("cmp x9, #7");                                          // recognize a nested Mixed wrapper
    emitter.instruction("b.ne __rt_mixed_array_set_assoc_store");               // ordinary values use normal slot replacement
    emitter.instruction("ldr x9, [x0, #16]");                                   // inspect the persistent reference marker
    emitter.instruction("cmp x9, #1");                                          // recognize shared PHP reference storage
    emitter.instruction("b.eq __rt_mixed_array_set_reference");                 // write through the existing reference identity
    emitter.label("__rt_mixed_array_set_assoc_store");
    emitter.instruction("ldr x10, [sp, #0]");                                   // recover the concrete owning cell
    emitter.instruction("ldr x10, [x10, #8]");                                  // reload its hash payload after lookup
    emitter.instruction("str x10, [sp, #48]");                                  // remember the table handed to the hash-set helper
    emitter.instruction("mov x0, x10");                                         // pass the current hash table to the hash-set helper
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload the normalized key low word
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the normalized key high word
    emitter.instruction("ldr x3, [sp, #24]");                                   // reload the boxed Mixed value pointer
    emitter.instruction("mov x4, xzr");                                         // boxed Mixed hash values only use the low payload word
    emitter.instruction("mov x5, #7");                                          // runtime value tag 7 = boxed Mixed
    emitter.instruction("bl __rt_hash_set");                                    // insert or update the hash entry, preserving PHP key semantics
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the owning Mixed cell after hash mutation
    // Releasing the overwritten value can run a destructor that writes this same array through
    // the cell; a write that grows it publishes a new table and frees the one handed to
    // `__rt_hash_set`, whose return is then stale. The cell's table is the live one.
    emitter.instruction("ldr x11, [x10, #8]");                                  // the table the cell holds now
    emitter.instruction("ldr x12, [sp, #48]");                                  // the table handed to the hash-set helper
    emitter.instruction("cmp x11, x12");                                        // did a reentrant write replace it?
    emitter.instruction("b.ne __rt_mixed_array_set_done");                      // yes: keep the newer table the cell already holds
    emitter.instruction("str x0, [x10, #8]");                                   // publish the possibly-reallocated hash table back to the Mixed cell
    emitter.instruction("b __rt_mixed_array_set_done");                         // finish after mutating the associative array

    emitter.label("__rt_mixed_array_set_object");
    emitter.instruction("ldr x10, [x0, #8]");                                   // load object payload from the Mixed cell
    emit_branch_if_null_container(emitter, "x10", "x9", "__rt_mixed_array_set_autovivify");
    emitter.instruction("str x10, [sp, #32]");                                  // save object receiver while boxing the offset
    emitter.instruction("ldr x11, [x10]");                                      // load object class id
    abi::emit_symbol_address(emitter, "x12", "_spl_fixed_array_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // load SplFixedArray class id
    emitter.instruction("cmp x11, x12");                                        // is this a SplFixedArray object?
    emitter.instruction("b.eq __rt_mixed_array_set_spl_fixed");                 // dispatch to SplFixedArray::offsetSet
    abi::emit_symbol_address(emitter, "x12", "_spl_dll_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // load SplDoublyLinkedList class id
    emitter.instruction("cmp x11, x12");                                        // is this a SplDoublyLinkedList object?
    emitter.instruction("b.eq __rt_mixed_array_set_spl_dll");                   // dispatch to the shared list offsetSet helper
    abi::emit_symbol_address(emitter, "x12", "_spl_stack_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // load SplStack class id
    emitter.instruction("cmp x11, x12");                                        // is this a SplStack object?
    emitter.instruction("b.eq __rt_mixed_array_set_spl_dll");                   // SplStack shares list storage
    abi::emit_symbol_address(emitter, "x12", "_spl_queue_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // load SplQueue class id
    emitter.instruction("cmp x11, x12");                                        // is this a SplQueue object?
    emitter.instruction("b.eq __rt_mixed_array_set_spl_dll");                   // SplQueue shares list storage
    emitter.instruction("b __rt_mixed_array_set_php_offset_set");               // any other class may still be a PHP ArrayAccess
    emitter.label("__rt_mixed_array_set_spl_fixed");
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload normalized key high word
    emitter.instruction("cmn x11, #2");                                         // does the internal append tuple require a null offset?
    emitter.instruction("b.eq __rt_mixed_array_set_spl_fixed_null_key");        // box append offsets as PHP null
    emitter.instruction("cmn x11, #1");                                         // restore the integer-key comparison
    emitter.instruction("b.eq __rt_mixed_array_set_spl_fixed_int_key");         // integer keys box as Mixed int
    emitter.instruction("mov x0, #1");                                          // tag = string for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key string pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // key string length
    emitter.instruction("b __rt_mixed_array_set_spl_fixed_box_key");            // share offsetSet after key boxing
    emitter.label("__rt_mixed_array_set_spl_fixed_int_key");
    emitter.instruction("mov x0, #0");                                          // tag = int for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key integer payload
    emitter.instruction("mov x2, #0");                                          // integer keys have no high payload
    emitter.instruction("b __rt_mixed_array_set_spl_fixed_box_key");            // integer offsets use the common boxing call
    emitter.label("__rt_mixed_array_set_spl_fixed_null_key");
    emitter.instruction("mov x0, #8");                                          // runtime tag 8 represents PHP null
    emitter.instruction("mov x1, #0");                                          // null has no low payload
    emitter.instruction("mov x2, #0");                                          // null has no high payload
    emitter.label("__rt_mixed_array_set_spl_fixed_box_key");
    emitter.instruction("bl __rt_mixed_from_value");                            // allocate the boxed ArrayAccess offset
    emitter.instruction("mov x1, x0");                                          // pass boxed offset as argument 1
    emitter.instruction("ldr x0, [sp, #32]");                                   // pass unboxed SplFixedArray receiver as argument 0
    emitter.instruction("ldr x2, [sp, #24]");                                   // pass owned Mixed value as argument 2
    emitter.instruction("bl __rt_spl_fixed_offset_set");                        // write through SplFixedArray::offsetSet
    emitter.instruction("b __rt_mixed_array_set_done");                         // value ownership was consumed by offsetSet
    emitter.label("__rt_mixed_array_set_spl_dll");
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload normalized key high word
    emitter.instruction("cmn x11, #2");                                         // does the internal append tuple require a null offset?
    emitter.instruction("b.eq __rt_mixed_array_set_spl_dll_null_key");          // box append offsets as PHP null
    emitter.instruction("cmn x11, #1");                                         // restore the integer-key comparison
    emitter.instruction("b.eq __rt_mixed_array_set_spl_dll_int_key");           // integer keys box as Mixed int
    emitter.instruction("mov x0, #1");                                          // tag = string for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key string pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // key string length
    emitter.instruction("b __rt_mixed_array_set_spl_dll_box_key");              // share offsetSet after key boxing
    emitter.label("__rt_mixed_array_set_spl_dll_int_key");
    emitter.instruction("mov x0, #0");                                          // tag = int for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key integer payload
    emitter.instruction("mov x2, #0");                                          // integer keys have no high payload
    emitter.instruction("b __rt_mixed_array_set_spl_dll_box_key");              // integer offsets use the common boxing call
    emitter.label("__rt_mixed_array_set_spl_dll_null_key");
    emitter.instruction("mov x0, #8");                                          // runtime tag 8 represents PHP null
    emitter.instruction("mov x1, #0");                                          // null has no low payload
    emitter.instruction("mov x2, #0");                                          // null has no high payload
    emitter.label("__rt_mixed_array_set_spl_dll_box_key");
    emitter.instruction("bl __rt_mixed_from_value");                            // allocate the boxed ArrayAccess offset
    emitter.instruction("mov x1, x0");                                          // pass boxed offset as argument 1
    emitter.instruction("ldr x0, [sp, #32]");                                   // pass unboxed SPL list receiver as argument 0
    emitter.instruction("ldr x2, [sp, #24]");                                   // pass owned Mixed value as argument 2
    emitter.instruction("bl __rt_spl_dll_offset_set");                          // write through the shared SPL list offsetSet helper
    emitter.instruction("b __rt_mixed_array_set_done");                         // value ownership was consumed by offsetSet

    // Classes above are the runtime's OWN containers, recognised by class id. Everything else is a
    // PHP class, and its `ArrayAccess::offsetSet` is reachable only through the dense method table
    // — without this the write was DROPPED in silence: `$m["b"] = 9` on an `ArrayObject` held in a
    // `mixed` slot left the object untouched and said nothing.
    emitter.label("__rt_mixed_array_set_php_offset_set");
    emitter.instruction("tbnz x11, #63, __rt_mixed_array_set_not_indexable");   // synthetic negative ids cannot index metadata
    abi::emit_load_symbol_to_reg(emitter, "x12", "_class_iface_method_count", 0);
    emitter.instruction("cmp x11, x12");                                        // is the id within the dense table?
    emitter.instruction("b.hs __rt_mixed_array_set_not_indexable");             // out-of-range ids have no entry
    abi::emit_symbol_address(emitter, "x12", "_class_offsetset_ptrs");
    emitter.instruction("ldr x12, [x12, x11, lsl #3]");                         // resolve the concrete or inherited offsetSet
    emitter.instruction("cbz x12, __rt_mixed_array_set_not_indexable");         // 0 means the class is not ArrayAccess at all
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload normalized key high word
    emitter.instruction("cmn x11, #2");                                         // does the internal append tuple require a null offset?
    emitter.instruction("b.eq __rt_mixed_array_set_php_null_key");              // box append offsets as PHP null
    emitter.instruction("cmn x11, #1");                                         // restore the integer-key comparison
    emitter.instruction("b.eq __rt_mixed_array_set_php_int_key");               // integer keys box as Mixed int
    emitter.instruction("mov x0, #1");                                          // tag = string for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key string pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // key string length
    emitter.instruction("b __rt_mixed_array_set_php_box_key");                  // share offsetSet after key boxing
    emitter.label("__rt_mixed_array_set_php_int_key");
    emitter.instruction("mov x0, #0");                                          // tag = int for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key integer payload
    emitter.instruction("mov x2, #0");                                          // integer keys have no high payload
    emitter.instruction("b __rt_mixed_array_set_php_box_key");                  // integer offsets use the common boxing call
    emitter.label("__rt_mixed_array_set_php_null_key");
    emitter.instruction("mov x0, #8");                                          // runtime tag 8 represents PHP null
    emitter.instruction("mov x1, #0");                                          // null has no low payload
    emitter.instruction("mov x2, #0");                                          // null has no high payload
    emitter.label("__rt_mixed_array_set_php_box_key");
    emitter.instruction("bl __rt_mixed_from_value");                            // allocate the boxed ArrayAccess offset
    emitter.instruction("str x0, [sp, #8]");                                    // stash the box; key_lo has served its purpose
    // -- publish callback arguments until offsetSet returns or throws --
    emitter.instruction("add x11, sp, #24");                                    // address the consumed value owner
    abi::emit_push_call_operand_owner(emitter, "x11", false);
    emitter.instruction("add x11, sp, #56");                                    // address the boxed key above the first 48-byte record
    abi::emit_push_call_operand_owner(emitter, "x11", false);
    emitter.instruction("ldr x1, [sp, #104]");                                  // borrow the boxed key above two cleanup records
    emitter.instruction("ldr x0, [sp, #128]");                                  // pass unboxed receiver above both records
    emitter.instruction("ldr x2, [sp, #120]");                                  // borrow the consumed value above both records
    emitter.instruction("ldr x11, [x0]");                                       // reload class id, clobbered across the boxing call
    abi::emit_symbol_address(emitter, "x12", "_class_offsetset_ptrs");
    emitter.instruction("ldr x12, [x12, x11, lsl #3]");                         // re-resolve offsetSet for the same class
    emitter.instruction("blr x12");                                             // write through PHP's ArrayAccess::offsetSet
    // A PHP method BORROWS both arguments, where the SPL helpers CONSUME the value. This frame
    // therefore releases the offset it boxed and the value its own contract says it consumed.
    abi::emit_pop_call_operand_owner(emitter);
    emitter.instruction("ldr x0, [sp, #56]");                                   // reload the key above the remaining value-owner record
    emitter.instruction("bl __rt_decref_mixed");                                // release the scalar key while the value is still protected
    abi::emit_pop_call_operand_owner(emitter);
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the boxed value
    emitter.instruction("bl __rt_decref_mixed");                                // release it too
    emitter.instruction("b __rt_mixed_array_set_done");                         // both releases done: leave through the shared epilogue

    // PHP refuses to index an object that is not ArrayAccess, on writes exactly as on reads.
    emitter.label("__rt_mixed_array_set_not_indexable");
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the boxed value
    emitter.instruction("bl __rt_decref_mixed");                                // release it before leaving through the Error
    emitter.instruction("ldr x0, [sp, #32]");                                   // pass the receiver to name its class
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the helper frame before the tail-call
    emitter.instruction("b __rt_throw_object_not_array");                       // never returns

    emit_string_payload_set_aarch64(emitter);
    // -- reject a Closure after retiring the consumed write value --
    // A callable descriptor has no class id to look up, but PHP still names it as Closure.
    emitter.label("__rt_mixed_array_set_closure_not_indexable");
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the owned boxed value consumed by the rejected write
    emitter.instruction("bl __rt_decref_mixed");                                // retire the unused value before constructing its Error
    abi::emit_symbol_address(emitter, "x1", "_closure_class_name");
    abi::emit_load_int_immediate(emitter, "x2", CLOSURE_CLASS_NAME.len() as i64);
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore the caller frame before the named-error tail call
    emitter.instruction("add sp, sp, #80");                                     // release the setter frame before unwinding
    emitter.instruction("b __rt_throw_object_not_array_name");                  // throw a catchable Error using the literal Closure name

    emitter.label("__rt_mixed_array_set_reference");
    emitter.instruction("ldr x1, [sp, #24]");                                   // borrow the incoming value for reference assignment
    emitter.instruction("bl __rt_reference_replace");                           // publish an independent value in the existing shared wrapper
    emitter.instruction("bl __rt_decref_any");                                  // release the replaced child after publication
    emitter.label("__rt_mixed_array_set_drop");
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the unused boxed value
    emitter.instruction("bl __rt_decref_mixed");                                // release the boxed value when the write cannot be applied
    emitter.label("__rt_mixed_array_set_done");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to generated code
    // A boxed buffer handle (tag 15): the hi word names the element shape.
    emitter.label("__rt_mixed_array_set_buffer");
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload key_hi
    emitter.instruction("cmn x11, #1");                                         // only integer keys address a buffer
    emitter.instruction("b.ne __rt_mixed_array_set_drop");                      // a string key cannot be applied
    emitter.instruction("ldr x1, [sp, #8]");                                    // the element index
    emitter.instruction("ldr x3, [sp, #24]");                                   // the boxed value the write consumes
    emitter.instruction("bl __rt_mixed_buffer_set");                            // store the element and release the boxed value
    emitter.instruction("b __rt_mixed_array_set_done");                         // the helper consumed the value
}

/// x86_64 implementation of the `__rt_mixed_array_set` runtime helper.
///
/// Input registers (SysV ABI):
/// - `rdi`: pointer to the target boxed `Mixed` cell (nullable)
/// - `rsi`: key low word (array index or normalized hash low word)
/// - `rdx`: key high word (integer-key sentinel `-1` or hash high word)
/// - `rcx`: pointer to the boxed `Mixed` value being written
///
/// Behavior mirrors the ARM64 version with x86_64-specific register and instruction encoding.
/// The helper frame is 64 bytes; callee-saved register `rbp` is preserved.
fn emit_mixed_array_set_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_array_set ---");
    emitter.label_global("__rt_mixed_array_set");

    // Inputs (SysV): rdi = mixed_ptr, rsi = key_lo, rdx = key_hi, rcx = value_mixed_ptr.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable helper frame
    emitter.instruction("sub rsp, 64");                                         // reserve slots for inputs, array state, and indexes
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the target Mixed cell
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save key_lo for indexed-array addressing
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save key_hi so integer keys can be distinguished
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save the boxed value consumed by the write
    emitter.instruction("mov rax, rdi");                                        // pass the possibly referenced receiver
    emitter.instruction("call __rt_mixed_deref_for_write");                     // follow references and element reference markers to the writable value
    emitter.instruction("mov rdi, rax");                                        // restore the concrete receiver argument
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the concrete receiver for payload publication

    emitter.instruction("test rdi, rdi");                                       // non-existent Mixed targets cannot be mutated
    emitter.instruction("je __rt_mixed_array_set_drop");                        // drop the value when the target is null
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the boxed payload tag
    emitter.instruction("cmp r10, 4");                                          // is the Mixed payload an indexed array?
    emitter.instruction("je __rt_mixed_array_set_indexed");                     // route indexed arrays to slot-based mutation
    emitter.instruction("cmp r10, 5");                                          // is the Mixed payload an associative array?
    emitter.instruction("je __rt_mixed_array_set_assoc");                       // route hash arrays to key-based mutation
    emitter.instruction("cmp r10, 6");                                          // is the Mixed payload an object?
    emitter.instruction("je __rt_mixed_array_set_object");                      // route runtime-managed ArrayAccess objects to offsetSet
    emitter.instruction("cmp r10, 10");                                         // callable payloads are PHP Closure objects
    emitter.instruction("je __rt_mixed_array_set_closure_not_indexable");       // reject the write without treating its descriptor as a class-table object
    emitter.instruction("cmp r10, 8");                                          // is the target a canonical Mixed null?
    emitter.instruction("je __rt_mixed_array_set_autovivify");                  // PHP keyed writes autovivify null into an array
    emitter.instruction("cmp r10, 1");                                          // is the Mixed payload a string?
    emitter.instruction("je __rt_mixed_array_set_string");                      // a string takes PHP's string offset write
    emitter.instruction("cmp r10, 15");                                         // tag 15 is a boxed buffer handle
    emitter.instruction("je __rt_mixed_array_set_buffer");                      // element accesses go through the buffer descriptor
    emitter.instruction("jmp __rt_mixed_array_set_drop");                       // non-array Mixed payloads cannot be mutated here
    emitter.label("__rt_mixed_array_set_indexed");
    emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                        // load the indexed-array pointer from the Mixed payload
    emit_branch_if_null_container(emitter, "r10", "r11", "__rt_mixed_array_set_autovivify");
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload key_hi
    emitter.instruction("cmp r11, -1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("jne __rt_mixed_array_set_promote");                    // string keys promote the indexed payload to hash storage (PHP semantics)
    emitter.instruction("mov r9, QWORD PTR [rbp - 16]");                        // reload the requested integer index
    emitter.instruction("cmp r9, 0");                                           // reject negative indexes before touching storage
    emitter.instruction("jl __rt_mixed_array_set_promote");                     // negative integer keys require associative PHP-array storage
    emitter.instruction("cmp r9, QWORD PTR [r10]");                             // compare the requested key with the packed logical length
    emitter.instruction("ja __rt_mixed_array_set_promote");                     // sparse writes require hashes so gaps remain absent
    emitter.instruction("mov r8, QWORD PTR [r10 - 8]");                         // load the packed indexed-array metadata
    emitter.instruction("shr r8, 8");                                           // move the value_type tag into the low byte
    emitter.instruction("and r8, 0x7f");                                        // isolate the runtime value_type tag
    emitter.instruction("mov rsi, r8");                                         // pass the source value_type tag to the Mixed conversion helper
    emitter.instruction("mov rdi, r10");                                        // pass the indexed array to the Mixed conversion helper
    emitter.instruction("call __rt_array_to_mixed");                            // split shared arrays and normalize slots before writing Mixed values
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the unique array pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell after the helper call
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // publish the unique array pointer back into the Mixed cell
    emitter.instruction("mov r11, QWORD PTR [rax]");                            // load the post-conversion logical length
    emitter.instruction("mov QWORD PTR [rbp - 56], r11");                       // preserve the original length for overwrite and extension checks
    emitter.instruction("mov r9, QWORD PTR [rbp - 16]");                        // reload the requested integer index
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // preserve the target index across growth and release helpers

    emitter.label("__rt_mixed_array_set_grow_check");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the current unique array pointer
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload the target index
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");                        // load the current capacity
    emitter.instruction("cmp r9, r11");                                         // does the target index fit in the current capacity?
    emitter.instruction("jb __rt_mixed_array_set_grow_ready");                  // skip growth once the destination slot is addressable
    emitter.instruction("mov rdi, r10");                                        // pass the current array pointer to the growth helper
    emitter.instruction("call __rt_array_grow");                                // grow the unique array until the target slot fits
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the possibly reallocated array pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the owning Mixed cell
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // publish the grown array pointer back into the Mixed cell
    emitter.instruction("jmp __rt_mixed_array_set_grow_check");                 // continue growing until the target slot fits

    emitter.label("__rt_mixed_array_set_grow_ready");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the final array pointer
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload the target index
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the original logical length
    emitter.instruction("cmp r9, r11");                                         // does this write overwrite an existing slot?
    emitter.instruction("jae __rt_mixed_array_set_skip_release");               // writes past the old end do not replace an existing Mixed cell
    emitter.instruction("mov rax, QWORD PTR [r10 + 24 + r9 * 8]");              // load the previous boxed Mixed pointer from the slot
    emitter.instruction("test rax, rax");                                       // recognize an absent previous slot
    emitter.instruction("jz __rt_mixed_array_set_release_slot");                // absent slots contain no persistent reference
    emitter.instruction("cmp QWORD PTR [rax], 11");                             // invoker-backed variadic slots must retain caller identity
    emitter.instruction("je __rt_mixed_array_set_promote");                     // share hash_set's ownership-safe invoker writeback
    emitter.instruction(&format!("cmp QWORD PTR [rax], {}", ARRAY_GLOBAL_REF_CELL_TAG)); // does the slot own a share of a global reference?
    emitter.instruction("je __rt_mixed_array_set_owned_ref");                   // a plain write goes through it
    emitter.instruction(&format!("cmp QWORD PTR [rax], {}", ARRAY_LOCAL_REF_CELL_TAG)); // does the slot own a share of a local reference?
    emitter.instruction("je __rt_mixed_array_set_owned_ref");                   // a plain write goes through it
    emitter.instruction("cmp QWORD PTR [rax], 7");                              // recognize a nested Mixed wrapper
    emitter.instruction("jne __rt_mixed_array_set_release_slot");               // ordinary values use normal slot replacement
    emitter.instruction("cmp QWORD PTR [rax + 16], 1");                         // inspect the persistent reference marker
    emitter.instruction("je __rt_mixed_array_set_reference");                   // write through the existing reference identity
    emitter.instruction("jmp __rt_mixed_array_set_release_slot");               // ordinary boxes are simply replaced
    // -- an element reference marker `{12|13, cell, source_tag}`: `=&` rebinds it, a value goes through --
    emitter.label("__rt_mixed_array_set_owned_ref");
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // the incoming box
    emitter.instruction("test rsi, rsi");                                       // a null box is a plain value
    emitter.instruction("jz __rt_mixed_array_set_store_through");               // write it through the reference
    emitter.instruction("mov r11, QWORD PTR [rsi]");                            // inspect the incoming box's tag
    emitter.instruction(&format!("cmp r11, {}", INVOKER_ARG_REF_CELL_TAG));     // is the incoming value a reference too?
    emitter.instruction("je __rt_mixed_array_set_release_slot");                // `=&` rebinds: release this slot's share, store the new one
    emitter.instruction(&format!("cmp r11, {}", ARRAY_GLOBAL_REF_CELL_TAG));    // is the incoming value a global reference?
    emitter.instruction("je __rt_mixed_array_set_release_slot");                // `=&` rebinds: release this slot's share, store the new one
    emitter.instruction(&format!("cmp r11, {}", ARRAY_LOCAL_REF_CELL_TAG));     // is the incoming value a local reference?
    emitter.instruction("je __rt_mixed_array_set_release_slot");                // `=&` rebinds: release this slot's share, store the new one
    emitter.label("__rt_mixed_array_set_store_through");
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // keep the slot's marker for the typed-cell fallback
    emitter.instruction("mov rdi, rax");                                        // the slot's marker box
    emitter.instruction("xor edx, edx");                                        // a box has no high word
    emitter.instruction("mov ecx, 7");                                          // runtime value tag 7 = boxed Mixed
    emitter.instruction("call __rt_ref_marker_store");                          // write the value into the shared reference cell
    emitter.instruction("test rax, rax");                                       // was the value written through?
    emitter.instruction("jnz __rt_mixed_array_set_done");                       // the slot keeps its marker; nothing else to store
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // a typed cell: replace the marker as before
    // Publish-before-retire (see the AArch64 arm).
    emitter.label("__rt_mixed_array_set_release_slot");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the attached array before any destructor can reenter
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // recover the index after marker inspection
    emitter.instruction("mov r11, QWORD PTR [rbp - 32]");                       // transfer the consumed replacement into the attached slot
    emitter.instruction("mov QWORD PTR [r10 + 24 + r9 * 8], r11");              // publish before retiring the previous owner's final reference
    abi::emit_unary_cleanup_preserving_exception(emitter, "__rt_decref_mixed", "rax");
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_throw_current");
    abi::emit_jump(emitter, "__rt_mixed_array_set_done");
    emitter.label("__rt_mixed_array_set_skip_release");

    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the array pointer after the release helper
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload the target index after the release helper
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the new boxed Mixed value
    emitter.instruction("mov QWORD PTR [r10 + 24 + r9 * 8], rax");              // store the new boxed Mixed pointer into the target slot

    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the original logical length for extension checks
    emitter.instruction("cmp r9, r11");                                         // did the write extend beyond the old logical length?
    emitter.instruction("jb __rt_mixed_array_set_done");                        // overwrites leave the logical length unchanged
    emitter.instruction("mov r8, r11");                                         // start zero-filling at the old logical end
    emitter.label("__rt_mixed_array_set_extend_loop");
    emitter.instruction("cmp r8, r9");                                          // have all gap slots before the target been initialized?
    emitter.instruction("jae __rt_mixed_array_set_store_len");                  // stop once the loop reaches the written slot
    emitter.instruction("mov QWORD PTR [r10 + 24 + r8 * 8], 0");                // initialize the gap slot to null
    emitter.instruction("add r8, 1");                                           // advance to the next gap slot
    emitter.instruction("jmp __rt_mixed_array_set_extend_loop");                // continue zero-filling until the target slot is reached
    emitter.label("__rt_mixed_array_set_store_len");
    emitter.instruction("lea r8, [r9 + 1]");                                    // compute the new logical length
    emitter.instruction("mov QWORD PTR [r10], r8");                             // store the extended logical length
    emitter.instruction("jmp __rt_mixed_array_set_done");                       // finish after extending the array

    emitter.label("__rt_mixed_array_set_autovivify");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the existing null-shaped Mixed cell
    emitter.instruction("call __rt_mixed_cell_autovivify_array");               // install a fresh empty indexed array in the cell
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the now-indexed receiver cell
    emitter.instruction("jmp __rt_mixed_array_set_indexed");                    // apply the original key/value through the normal setter

    emitter.label("__rt_mixed_array_set_promote");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell for the promotion helper
    emitter.instruction("call __rt_mixed_cell_promote_to_hash");                // convert the indexed payload to hash storage in the cell
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell (now tag 5)
    emitter.instruction("jmp __rt_mixed_array_set_assoc");                      // finish the write through the associative path

    emitter.label("__rt_mixed_array_set_assoc");
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // pass the associative payload to its COW boundary
    emitter.instruction("call __rt_hash_ensure_unique");                        // detach shared hash storage before examining reference slots
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // recover the concrete owning cell
    emitter.instruction("mov QWORD PTR [rdi + 8], rax");                        // publish the unique hash before any keyed write
    emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                        // load the associative-array hash pointer from the Mixed payload
    emit_branch_if_null_container(emitter, "r10", "r11", "__rt_mixed_array_set_autovivify");
    emitter.instruction("mov rdi, r10");                                        // look up the existing hash slot before replacement
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the normalized key low word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // pass the normalized key high word
    emitter.instruction("call __rt_hash_get");                                  // read a borrowed entry and its storage tag
    emitter.instruction("test rax, rax");                                       // check whether this key already exists
    emitter.instruction("jz __rt_mixed_array_set_assoc_store");                 // new keys use ordinary insertion
    emitter.instruction("cmp rcx, 7");                                          // only boxed entries can contain a reference
    emitter.instruction("jne __rt_mixed_array_set_assoc_store");                // typed entries use ordinary replacement
    emitter.instruction("mov rax, rdi");                                        // inspect the borrowed boxed entry
    emitter.instruction("test rax, rax");                                       // recognize an absent previous slot
    emitter.instruction("jz __rt_mixed_array_set_assoc_store");                 // absent slots contain no persistent reference
    emitter.instruction("cmp QWORD PTR [rax], 7");                              // recognize a nested Mixed wrapper
    emitter.instruction("jne __rt_mixed_array_set_assoc_store");                // ordinary values use normal slot replacement
    emitter.instruction("cmp QWORD PTR [rax + 16], 1");                         // inspect the persistent reference marker
    emitter.instruction("je __rt_mixed_array_set_reference");                   // write through the existing reference identity
    emitter.label("__rt_mixed_array_set_assoc_store");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // recover the concrete owning cell
    emitter.instruction("mov r10, QWORD PTR [r10 + 8]");                        // reload its hash payload after lookup
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // remember the table handed to the hash-set helper
    emitter.instruction("mov rdi, r10");                                        // pass the current hash table to the hash-set helper
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the normalized key low word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the normalized key high word
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the boxed Mixed value pointer
    emitter.instruction("xor r8, r8");                                          // boxed Mixed hash values only use the low payload word
    emitter.instruction("mov r9, 7");                                           // runtime value tag 7 = boxed Mixed
    emitter.instruction("call __rt_hash_set");                                  // insert or update the hash entry, preserving PHP key semantics
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the owning Mixed cell after hash mutation
    // A reentrant write that grew the array already published the live table (see the AArch64 arm).
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");                        // the table the cell holds now
    emitter.instruction("cmp r11, QWORD PTR [rbp - 48]");                       // did a reentrant write replace the table handed to the helper?
    emitter.instruction("jne __rt_mixed_array_set_done");                       // yes: keep the newer table the cell already holds
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // publish the possibly-reallocated hash table back to the Mixed cell
    emitter.instruction("jmp __rt_mixed_array_set_done");                       // finish after mutating the associative array

    emitter.label("__rt_mixed_array_set_object");
    emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                        // load object payload from the Mixed cell
    emit_branch_if_null_container(emitter, "r10", "r11", "__rt_mixed_array_set_autovivify");
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save object receiver while boxing the offset
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load object class id
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_fixed_array_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is this a SplFixedArray object?
    emitter.instruction("je __rt_mixed_array_set_spl_fixed");                   // dispatch to SplFixedArray::offsetSet
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_dll_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is this a SplDoublyLinkedList object?
    emitter.instruction("je __rt_mixed_array_set_spl_dll");                     // dispatch to the shared list offsetSet helper
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_stack_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is this a SplStack object?
    emitter.instruction("je __rt_mixed_array_set_spl_dll");                     // SplStack shares list storage
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_queue_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is this a SplQueue object?
    emitter.instruction("je __rt_mixed_array_set_spl_dll");                     // SplQueue shares list storage
    emitter.instruction("jmp __rt_mixed_array_set_php_offset_set");             // any other class may still be a PHP ArrayAccess
    emitter.label("__rt_mixed_array_set_spl_fixed");
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload normalized key high word
    emitter.instruction("cmp r11, -2");                                         // does the internal append tuple require a null offset?
    emitter.instruction("je __rt_mixed_array_set_spl_fixed_null_key");          // box append offsets as PHP null
    emitter.instruction("cmp r11, -1");                                         // restore the integer-key comparison
    emitter.instruction("je __rt_mixed_array_set_spl_fixed_int_key");           // integer keys box as Mixed int
    emitter.instruction("mov rax, 1");                                          // tag = string for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key string pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // key string length
    emitter.instruction("jmp __rt_mixed_array_set_spl_fixed_box_key");          // share offsetSet after key boxing
    emitter.label("__rt_mixed_array_set_spl_fixed_int_key");
    emitter.instruction("mov rax, 0");                                          // tag = int for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key integer payload
    emitter.instruction("xor esi, esi");                                        // integer keys have no high payload
    emitter.instruction("jmp __rt_mixed_array_set_spl_fixed_box_key");          // integer offsets use the common boxing call
    emitter.label("__rt_mixed_array_set_spl_fixed_null_key");
    emitter.instruction("mov rax, 8");                                          // runtime tag 8 represents PHP null
    emitter.instruction("xor edi, edi");                                        // null has no low payload
    emitter.instruction("xor esi, esi");                                        // null has no high payload
    emitter.label("__rt_mixed_array_set_spl_fixed_box_key");
    emitter.instruction("call __rt_mixed_from_value");                          // allocate the boxed ArrayAccess offset
    emitter.instruction("mov rsi, rax");                                        // pass boxed offset as argument 1
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // pass unboxed SplFixedArray receiver as argument 0
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // pass owned Mixed value as argument 2
    emitter.instruction("call __rt_spl_fixed_offset_set");                      // write through SplFixedArray::offsetSet
    emitter.instruction("jmp __rt_mixed_array_set_done");                       // value ownership was consumed by offsetSet
    emitter.label("__rt_mixed_array_set_spl_dll");
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload normalized key high word
    emitter.instruction("cmp r11, -2");                                         // does the internal append tuple require a null offset?
    emitter.instruction("je __rt_mixed_array_set_spl_dll_null_key");            // box append offsets as PHP null
    emitter.instruction("cmp r11, -1");                                         // restore the integer-key comparison
    emitter.instruction("je __rt_mixed_array_set_spl_dll_int_key");             // integer keys box as Mixed int
    emitter.instruction("mov rax, 1");                                          // tag = string for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key string pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // key string length
    emitter.instruction("jmp __rt_mixed_array_set_spl_dll_box_key");            // share offsetSet after key boxing
    emitter.label("__rt_mixed_array_set_spl_dll_int_key");
    emitter.instruction("mov rax, 0");                                          // tag = int for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key integer payload
    emitter.instruction("xor esi, esi");                                        // integer keys have no high payload
    emitter.instruction("jmp __rt_mixed_array_set_spl_dll_box_key");            // integer offsets use the common boxing call
    emitter.label("__rt_mixed_array_set_spl_dll_null_key");
    emitter.instruction("mov rax, 8");                                          // runtime tag 8 represents PHP null
    emitter.instruction("xor edi, edi");                                        // null has no low payload
    emitter.instruction("xor esi, esi");                                        // null has no high payload
    emitter.label("__rt_mixed_array_set_spl_dll_box_key");
    emitter.instruction("call __rt_mixed_from_value");                          // allocate the boxed ArrayAccess offset
    emitter.instruction("mov rsi, rax");                                        // pass boxed offset as argument 1
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // pass unboxed SPL list receiver as argument 0
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // pass owned Mixed value as argument 2
    emitter.instruction("call __rt_spl_dll_offset_set");                        // write through the shared SPL list offsetSet helper
    emitter.instruction("jmp __rt_mixed_array_set_done");                       // value ownership was consumed by offsetSet

    // See the ARM64 path: the ids above are the runtime's own containers, everything else is a PHP
    // class whose `ArrayAccess::offsetSet` is only reachable through the dense method table.
    emitter.label("__rt_mixed_array_set_php_offset_set");
    emitter.instruction("test r11, r11");                                       // reject negative synthetic class ids
    emitter.instruction("js __rt_mixed_array_set_not_indexable");               // synthetic ids cannot index metadata
    emitter.instruction("cmp r11, QWORD PTR [rip + _class_iface_method_count]"); // is the id within the dense table?
    emitter.instruction("jae __rt_mixed_array_set_not_indexable");              // out-of-range ids have no entry
    emitter.instruction("lea r12, [rip + _class_offsetset_ptrs]");              // dense ArrayAccess::offsetSet table
    emitter.instruction("mov r12, QWORD PTR [r12 + r11 * 8]");                  // resolve the concrete or inherited offsetSet
    emitter.instruction("test r12, r12");                                       // 0 means the class is not ArrayAccess at all
    emitter.instruction("jz __rt_mixed_array_set_not_indexable");               // refuse rather than drop the write
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload normalized key high word
    emitter.instruction("cmp r11, -2");                                         // does the internal append tuple require a null offset?
    emitter.instruction("je __rt_mixed_array_set_php_null_key");                // box append offsets as PHP null
    emitter.instruction("cmp r11, -1");                                         // restore the integer-key comparison
    emitter.instruction("je __rt_mixed_array_set_php_int_key");                 // integer keys box as Mixed int
    emitter.instruction("mov rax, 1");                                          // tag = string for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key string pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // key string length
    emitter.instruction("jmp __rt_mixed_array_set_php_box_key");                // share offsetSet after key boxing
    emitter.label("__rt_mixed_array_set_php_int_key");
    emitter.instruction("mov rax, 0");                                          // tag = int for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key integer payload
    emitter.instruction("xor esi, esi");                                        // integer keys have no high payload
    emitter.instruction("jmp __rt_mixed_array_set_php_box_key");                // integer offsets use the common boxing call
    emitter.label("__rt_mixed_array_set_php_null_key");
    emitter.instruction("mov rax, 8");                                          // runtime tag 8 represents PHP null
    emitter.instruction("xor edi, edi");                                        // null has no low payload
    emitter.instruction("xor esi, esi");                                        // null has no high payload
    emitter.label("__rt_mixed_array_set_php_box_key");
    emitter.instruction("call __rt_mixed_from_value");                          // allocate the boxed ArrayAccess offset
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // stash the box; key_lo has served its purpose
    // -- publish callback arguments until offsetSet returns or throws --
    emitter.instruction("lea r11, [rbp - 32]");                                 // address the consumed value owner
    abi::emit_push_call_operand_owner(emitter, "r11", false);
    emitter.instruction("lea r11, [rbp - 16]");                                 // address the boxed key owner through the stable frame
    abi::emit_push_call_operand_owner(emitter, "r11", false);
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // borrow the published key
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // pass unboxed receiver as argument 0
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // pass the boxed value as argument 2
    emitter.instruction("mov r11, QWORD PTR [rdi]");                            // reload class id, clobbered across the boxing call
    emitter.instruction("lea r12, [rip + _class_offsetset_ptrs]");              // dense ArrayAccess::offsetSet table
    emitter.instruction("mov r12, QWORD PTR [r12 + r11 * 8]");                  // re-resolve offsetSet for the same class
    emitter.instruction("call r12");                                            // write through PHP's ArrayAccess::offsetSet
    // A PHP method BORROWS both arguments, where the SPL helpers CONSUME the value. This frame
    // therefore releases the offset it boxed and the value its own contract says it consumed.
    abi::emit_pop_call_operand_owner(emitter);
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the scalar key while the value is protected
    emitter.instruction("call __rt_decref_mixed");                              // release the boxed offset
    abi::emit_pop_call_operand_owner(emitter);
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the boxed value
    emitter.instruction("call __rt_decref_mixed");                              // release it too
    emitter.instruction("jmp __rt_mixed_array_set_done");                       // both releases done: leave through the shared epilogue

    // PHP refuses to index an object that is not ArrayAccess, on writes exactly as on reads.
    emitter.label("__rt_mixed_array_set_not_indexable");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the boxed value
    emitter.instruction("call __rt_decref_mixed");                              // release it before leaving through the Error
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // pass the receiver to name its class
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer before the tail-call
    emitter.instruction("jmp __rt_throw_object_not_array");                     // never returns

    emit_string_payload_set_x86_64(emitter);
    // -- reject a Closure after retiring the consumed write value --
    // A callable descriptor has no class id to look up, but PHP still names it as Closure.
    emitter.label("__rt_mixed_array_set_closure_not_indexable");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the owned boxed value consumed by the rejected write
    emitter.instruction("call __rt_decref_mixed");                              // retire the unused value before constructing its Error
    abi::emit_symbol_address(emitter, "rax", "_closure_class_name");
    abi::emit_load_int_immediate(emitter, "rdx", CLOSURE_CLASS_NAME.len() as i64);
    emitter.instruction("mov rsp, rbp");                                        // release the setter frame before the tail call
    emitter.instruction("pop rbp");                                             // restore the caller frame before unwinding
    emitter.instruction("jmp __rt_throw_object_not_array_name");                // throw a catchable Error using the literal Closure name

    emitter.label("__rt_mixed_array_set_reference");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // borrow the incoming value for reference assignment
    emitter.instruction("call __rt_reference_replace");                         // publish an independent value in the existing shared wrapper
    emitter.instruction("call __rt_decref_any");                                // release the replaced child after publication
    emitter.label("__rt_mixed_array_set_drop");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the unused boxed value
    emitter.instruction("call __rt_decref_mixed");                              // release the boxed value when the write cannot be applied
    emitter.label("__rt_mixed_array_set_done");
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return to generated code
    // A boxed buffer handle (tag 15): the hi word names the element shape.
    emitter.label("__rt_mixed_array_set_buffer");
    emitter.instruction("cmp QWORD PTR [rbp - 24], -1");                        // only integer keys address a buffer
    emitter.instruction("jne __rt_mixed_array_set_drop");                       // a string key cannot be applied
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // the element index
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // the boxed value the write consumes
    emitter.instruction("call __rt_mixed_buffer_set");                          // store the element and release the boxed value
    emitter.instruction("jmp __rt_mixed_array_set_done");                       // the helper consumed the value
}

const STRING_OFFSET_TYPE_ERROR_MSG_LEN: usize =
    "Cannot access offset of type string on string".len();

/// Emits the ARM64 string-payload arm of `__rt_mixed_array_set`: PHP's `$s[$i] = $v` when `$s`
/// is a boxed Mixed cell holding a string (a `mixed` parameter, a `global`, or a string local
/// whose `++` gave it boxed storage).
///
/// Runs inside the setter's 80-byte frame: `[sp, #0]` cell, `[sp, #8]`/`[sp, #16]` key words,
/// `[sp, #24]` boxed value; `[sp, #32..#56]` are free on this path, and `[sp, #16]` becomes the
/// retained-cell flag once the key is checked. The value is cast to a string,
/// `__rt_str_offset_set` builds the updated string, and the persisted result replaces the
/// cell's string payload, which the cell owns exclusively (as `__rt_mixed_free_deep` assumes).
/// The value box is consumed like every other arm. A string key has no integer offset and
/// throws PHP's `TypeError`.
///
/// Whenever the helper can warn, the cell is retained across it: a warning handler that
/// reassigns the variable releases the variable's reference, and the retained one then keeps
/// the cell alive. If it is the last one afterwards, the write is abandoned and the cell
/// released, which is what php does. An empty value at a reachable offset throws before any
/// warning, so that path takes no reference it could never give back.
fn emit_string_payload_set_aarch64(emitter: &mut Emitter) {
    emitter.label("__rt_mixed_array_set_string");
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload normalized key high word
    emitter.instruction("cmn x11, #1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("b.ne __rt_mixed_array_set_string_key_error");          // a string offset must be an integer
    emitter.instruction("ldr x0, [sp, #24]");                                   // pass the boxed value to the string cast
    emitter.instruction("bl __rt_mixed_cast_string");                           // x1/x2 = the value as a string
    emitter.instruction("stp x1, x2, [sp, #32]");                               // keep the cast value for the write and its release
    emitter.instruction("cbnz x2, __rt_mixed_array_set_string_write");          // a non-empty value cannot throw below
    emitter.instruction("mov x0, x1");                                          // release an empty cast value before the helper may throw
    emitter.instruction("bl __rt_heap_free_safe");                              // no-op for scratch, frees a persisted copy
    emitter.instruction("str xzr, [sp, #32]");                                  // nothing is left to release after the write
    emitter.label("__rt_mixed_array_set_string_write");
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the boxed value
    emitter.instruction("bl __rt_decref_mixed");                                // consume it now, before the helper may throw
    emitter.instruction("str xzr, [sp, #16]");                                  // no retained cell yet; the key high word is spent
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the cast value length
    emitter.instruction("cbnz x9, __rt_mixed_array_set_string_retain");         // a non-empty value returns from the helper, maybe after a warning
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the target Mixed cell
    emitter.instruction("ldr x11, [x10, #16]");                                 // subject string length
    emitter.instruction("ldr x12, [sp, #8]");                                   // the integer offset
    emitter.instruction("adds x12, x12, x11");                                  // the offset counted from the start; N/V keep the exact sum's sign
    emitter.instruction("b.ge __rt_mixed_array_set_string_call");               // it reaches the string (also past INT_MAX): an empty value throws before any warning
    emitter.label("__rt_mixed_array_set_string_retain");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the target Mixed cell
    emitter.instruction("bl __rt_heap_kind");                                   // is the cell heap-owned (refcounted)?
    emitter.instruction("cbz x0, __rt_mixed_array_set_string_call");            // a static cell cannot be freed by a handler
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the target Mixed cell
    emitter.instruction("bl __rt_incref");                                      // keep it alive across a warning handler
    emitter.instruction("mov x9, #1");                                          // remember the retained reference
    emitter.instruction("str x9, [sp, #16]");                                   // in the retained-cell flag
    emitter.label("__rt_mixed_array_set_string_call");
    emit_string_write_guard_aarch64(emitter);
    emitter.instruction("ldr x10, [sp, #48]");                                  // reload the target Mixed cell above the guard record
    emitter.instruction("ldr x1, [x10, #8]");                                   // subject string pointer
    emitter.instruction("ldr x2, [x10, #16]");                                  // subject string length
    emitter.instruction("ldr x0, [sp, #56]");                                   // the integer offset
    emitter.instruction("ldp x3, x4, [sp, #80]");                               // the value string
    emitter.instruction("bl __rt_str_offset_set");                              // x1/x2 = the updated string (scratch or heap)
    emitter.instruction("mov x0, sp");                                          // the guard record, which the helper returned past
    emitter.instruction("bl __rt_exception_unguard_owned");                     // unlink it; x1/x2 survive the call
    emitter.instruction("add sp, sp, #48");                                     // pop the guard record
    emitter.instruction("stp x1, x2, [sp, #48]");                               // keep the helper result across persistence
    emitter.instruction("bl __rt_str_persist");                                 // x1/x2 = an owned copy for the cell
    emitter.instruction("ldr x3, [sp, #48]");                                   // reload the helper result pointer
    emitter.instruction("stp x1, x2, [sp, #48]");                               // keep the owned payload
    emitter.instruction("cmp x1, x3");                                          // did persistence keep the helper block?
    emitter.instruction("b.eq __rt_mixed_array_set_string_owned");              // then there is no temporary to release
    emitter.instruction("mov x0, x3");                                          // release a heap-backed helper result that persist copied
    emitter.instruction("bl __rt_heap_free_safe");                              // no-op for concat scratch
    emitter.label("__rt_mixed_array_set_string_owned");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the retained-cell flag
    emitter.instruction("cbz x9, __rt_mixed_array_set_string_publish");         // no warning could have run a handler
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the target Mixed cell
    emitter.instruction("ldr w11, [x10, #-12]");                                // its refcount, from the uniform heap header
    emitter.instruction("cmp w11, #1");                                         // is the retained reference the last one?
    emitter.instruction("b.ne __rt_mixed_array_set_string_publish");            // the variable still holds the cell: write it
    emitter.instruction("ldr x0, [sp, #48]");                                   // a handler replaced the variable: drop the updated string
    emitter.instruction("bl __rt_heap_free_safe");                              // php abandons the write in that case
    emitter.instruction("ldr x0, [sp, #32]");                                   // the cast value string
    emitter.instruction("bl __rt_heap_free_safe");                              // release it (no-op for scratch)
    emitter.instruction("ldr x0, [sp, #0]");                                    // the abandoned cell
    emitter.instruction("bl __rt_decref_mixed");                                // release the last reference, freeing it
    emitter.instruction("b __rt_mixed_array_set_done");                         // the value was already consumed
    emitter.label("__rt_mixed_array_set_string_publish");
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the target Mixed cell
    emitter.instruction("ldr x0, [x10, #8]");                                   // the string payload being replaced
    emitter.instruction("bl __rt_heap_free_safe");                              // the cell owns its string payload exclusively
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the target Mixed cell
    emitter.instruction("ldp x1, x2, [sp, #48]");                               // reload the owned updated string
    emitter.instruction("str x1, [x10, #8]");                                   // publish the new string pointer
    emitter.instruction("str x2, [x10, #16]");                                  // publish the new string length
    emitter.instruction("ldr x0, [sp, #32]");                                   // the cast value string
    emitter.instruction("bl __rt_heap_free_safe");                              // release it (no-op for scratch)
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the retained-cell flag
    emitter.instruction("cbz x9, __rt_mixed_array_set_done");                   // nothing was retained
    emitter.instruction("ldr x0, [sp, #0]");                                    // the written cell
    emitter.instruction("bl __rt_decref_mixed");                                // give the retained reference back; the variable keeps the cell
    emitter.instruction("b __rt_mixed_array_set_done");                         // the value was already consumed

    emitter.label("__rt_mixed_array_set_string_key_error");
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the boxed value
    emitter.instruction("bl __rt_decref_mixed");                                // release it before leaving through the TypeError
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the helper frame before throwing
    crate::codegen_support::runtime::arrays::value_error::emit_throw_static_message_aarch64(
        emitter,
        "_spl_type_error_class_id",
        "_string_offset_type_error_msg",
        STRING_OFFSET_TYPE_ERROR_MSG_LEN,
    );
}

/// Emits the x86_64 string-payload arm of `__rt_mixed_array_set`; see the ARM64 variant.
///
/// Runs inside the setter's 64-byte frame: `[rbp - 8]` cell, `[rbp - 16]`/`[rbp - 24]` key
/// words, `[rbp - 32]` boxed value; `[rbp - 40..-64]` are free on this path.
fn emit_string_payload_set_x86_64(emitter: &mut Emitter) {
    emitter.label("__rt_mixed_array_set_string");
    emitter.instruction("cmp QWORD PTR [rbp - 24], -1");                        // does key_hi carry the integer-key sentinel?
    emitter.instruction("jne __rt_mixed_array_set_string_key_error");           // a string offset must be an integer
    // `__rt_mixed_cast_string` unboxes whatever `rax` holds (its `__rt_mixed_unbox` input), so
    // the box goes in both registers; `rax` still holds the receiver cell from the deref above.
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // pass the boxed value to the string cast
    emitter.instruction("mov rdi, rax");                                        // and in the documented argument register
    emitter.instruction("call __rt_mixed_cast_string");                         // rax/rdx = the value as a string
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep the cast value pointer
    emitter.instruction("mov QWORD PTR [rbp - 48], rdx");                       // keep the cast value length
    emitter.instruction("test rdx, rdx");                                       // is the cast value empty?
    emitter.instruction("jnz __rt_mixed_array_set_string_write");               // a non-empty value cannot throw below
    emitter.instruction("call __rt_heap_free_safe");                            // release an empty cast value before the helper may throw
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // nothing is left to release after the write
    emitter.label("__rt_mixed_array_set_string_write");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the boxed value
    emitter.instruction("call __rt_decref_mixed");                              // consume it now, before the helper may throw
    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // no retained cell yet; the key high word is spent
    emitter.instruction("cmp QWORD PTR [rbp - 48], 0");                         // is the cast value empty?
    emitter.instruction("jne __rt_mixed_array_set_string_retain");              // a non-empty value returns from the helper, maybe after a warning
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // the integer offset
    emitter.instruction("add r11, QWORD PTR [r10 + 16]");                       // the offset counted from the start
    emitter.instruction("jge __rt_mixed_array_set_string_call");                // an empty value there throws before any warning
    emitter.label("__rt_mixed_array_set_string_retain");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell
    emitter.instruction("call __rt_heap_kind");                                 // is the cell heap-owned (refcounted)?
    emitter.instruction("test eax, eax");                                       // kind 0 means static storage
    emitter.instruction("jz __rt_mixed_array_set_string_call");                 // a static cell cannot be freed by a handler
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell
    emitter.instruction("call __rt_incref");                                    // keep it alive across a warning handler
    emitter.instruction("mov QWORD PTR [rbp - 24], 1");                         // remember the retained reference
    emitter.label("__rt_mixed_array_set_string_call");
    emit_string_write_guard_x86_64(emitter);
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell
    emitter.instruction("mov rax, QWORD PTR [r10 + 8]");                        // subject string pointer
    emitter.instruction("mov rdx, QWORD PTR [r10 + 16]");                       // subject string length
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // the integer offset
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // the value string pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // the value string length
    emitter.instruction("call __rt_str_offset_set");                            // rax/rdx = the updated string (scratch or heap)
    emitter.instruction("mov rdi, rsp");                                        // the guard record, which the helper returned past
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep the result pointer across the unlink
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // keep the result length across the unlink
    emitter.instruction("call __rt_exception_unguard_owned");                   // unlink the record
    emitter.instruction("add rsp, 48");                                         // pop the guard record
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the result pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 64]");                       // reload the result length
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep the helper result across persistence
    emitter.instruction("call __rt_str_persist");                               // rax/rdx = an owned copy for the cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the helper result pointer
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep the owned payload pointer
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // keep the owned payload length
    emitter.instruction("cmp rax, r10");                                        // did persistence keep the helper block?
    emitter.instruction("je __rt_mixed_array_set_string_owned");                // then there is no temporary to release
    emitter.instruction("mov rax, r10");                                        // release a heap-backed helper result that persist copied
    emitter.instruction("call __rt_heap_free_safe");                            // no-op for concat scratch
    emitter.label("__rt_mixed_array_set_string_owned");
    emitter.instruction("cmp QWORD PTR [rbp - 24], 0");                         // was the cell retained?
    emitter.instruction("je __rt_mixed_array_set_string_publish");              // no warning could have run a handler
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell
    emitter.instruction("cmp DWORD PTR [r10 - 12], 1");                         // is the retained reference the last one?
    emitter.instruction("jne __rt_mixed_array_set_string_publish");             // the variable still holds the cell: write it
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // a handler replaced the variable: drop the updated string
    emitter.instruction("call __rt_heap_free_safe");                            // php abandons the write in that case
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // the cast value string
    emitter.instruction("call __rt_heap_free_safe");                            // release it (no-op for scratch)
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the abandoned cell
    emitter.instruction("call __rt_decref_mixed");                              // release the last reference, freeing it
    emitter.instruction("jmp __rt_mixed_array_set_done");                       // the value was already consumed
    emitter.label("__rt_mixed_array_set_string_publish");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell
    emitter.instruction("mov rax, QWORD PTR [r10 + 8]");                        // the string payload being replaced
    emitter.instruction("call __rt_heap_free_safe");                            // the cell owns its string payload exclusively
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the target Mixed cell
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the owned updated string pointer
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // publish the new string pointer
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // reload the owned updated string length
    emitter.instruction("mov QWORD PTR [r10 + 16], rax");                       // publish the new string length
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // the cast value string
    emitter.instruction("call __rt_heap_free_safe");                            // release it (no-op for scratch)
    emitter.instruction("cmp QWORD PTR [rbp - 24], 0");                         // was the cell retained?
    emitter.instruction("je __rt_mixed_array_set_done");                        // nothing was retained
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the written cell
    emitter.instruction("call __rt_decref_mixed");                              // give the retained reference back; the variable keeps the cell
    emitter.instruction("jmp __rt_mixed_array_set_done");                       // the value was already consumed

    emitter.label("__rt_mixed_array_set_string_key_error");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the boxed value
    emitter.instruction("call __rt_decref_mixed");                              // release it before leaving through the TypeError
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame before throwing
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    crate::codegen_support::runtime::arrays::value_error::emit_throw_static_message_x86_64(
        emitter,
        "_spl_type_error_class_id",
        "_string_offset_type_error_msg",
        STRING_OFFSET_TYPE_ERROR_MSG_LEN,
    );
}

/// Pushes an AArch64 unwind guard for the string write, 48 bytes below the setter's frame.
///
/// `__rt_str_offset_set` can warn, and a user error handler that throws unwinds straight past
/// this frame, so its normal-path releases never run. The record (`[sp]` link, `[sp, #8]`
/// cleanup, `[sp, #16]` data, `[sp, #24]` the retained cell or 0, `[sp, #32]` the cast value)
/// hands them to `__rt_mixed_array_set_string_unwind` instead. Every frame slot is `#48`
/// further from `sp` until the record is popped.
fn emit_string_write_guard_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #48");                                     // reserve the guard record below the frame
    abi::emit_symbol_address(emitter, "x9", "__rt_mixed_array_set_string_unwind");
    emitter.instruction("str x9, [sp, #8]");                                    // the cleanup the unwinder calls
    emitter.instruction("ldr x9, [sp, #64]");                                   // the retained-cell flag
    emitter.instruction("ldr x10, [sp, #48]");                                  // the target Mixed cell
    emitter.instruction("cmp x9, #0");                                          // was the cell retained?
    emitter.instruction("csel x10, x10, xzr, ne");                              // only a retained cell is ours to give back
    emitter.instruction("str x10, [sp, #24]");                                  // the cell owner, or 0
    emitter.instruction("ldr x9, [sp, #80]");                                   // the cast value pointer (0 once released)
    emitter.instruction("str x9, [sp, #32]");                                   // the cast value owner
    emitter.instruction("mov x0, sp");                                          // the record
    emitter.instruction("mov x1, #0");                                          // link it at the chain head
    emitter.instruction("bl __rt_exception_guard_owned");                       // publish it for the unwinder
}

/// Pushes the x86_64 unwind guard for the string write; see the AArch64 variant. Frame slots
/// are `rbp`-relative, so they keep their offsets while the record sits at `[rsp]`.
fn emit_string_write_guard_x86_64(emitter: &mut Emitter) {
    emitter.instruction("sub rsp, 48");                                         // reserve the guard record, keeping calls aligned
    emitter.instruction("lea r10, [rip + __rt_mixed_array_set_string_unwind]"); // the cleanup the unwinder calls
    emitter.instruction("mov QWORD PTR [rsp + 8], r10");                        // store it in the record
    emitter.instruction("xor r10d, r10d");                                      // no cell owner unless it was retained
    emitter.instruction("cmp QWORD PTR [rbp - 24], 0");                         // was the cell retained?
    emitter.instruction("cmovne r10, QWORD PTR [rbp - 8]");                     // then the target cell is ours to give back
    emitter.instruction("mov QWORD PTR [rsp + 24], r10");                       // the cell owner, or 0
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // the cast value pointer (0 once released)
    emitter.instruction("mov QWORD PTR [rsp + 32], r10");                       // the cast value owner
    emitter.instruction("mov rdi, rsp");                                        // the record
    emitter.instruction("xor esi, esi");                                        // link it at the chain head
    emitter.instruction("call __rt_exception_guard_owned");                     // publish it for the unwinder
}

/// Emits `__rt_mixed_array_set_string_unwind`, the cleanup the unwinder calls with the guard
/// record when a warning handler throws out of the string write: it frees the cast value and
/// gives back the retained cell reference, the two releases the normal path would have made.
fn emit_string_write_unwind(emitter: &mut Emitter) {
    emitter.label_global("__rt_mixed_array_set_string_unwind");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("push rbx");                                        // keep the record in a callee-saved register
        emitter.instruction("mov rbx, rdi");                                    // the guard record
        emitter.instruction("mov rax, QWORD PTR [rbx + 32]");                   // the cast value
        emitter.instruction("call __rt_heap_free_safe");                        // free it (no-op for scratch or 0)
        emitter.instruction("mov rax, QWORD PTR [rbx + 24]");                   // the retained cell, or 0
        emitter.instruction("test rax, rax");                                   // was a reference retained?
        emitter.instruction("jz __rt_mixed_array_set_string_unwind_done");      // nothing to give back
        emitter.instruction("call __rt_decref_mixed");                          // give the retained reference back
        emitter.label("__rt_mixed_array_set_string_unwind_done");
        emitter.instruction("pop rbx");                                         // restore the callee-saved register
        emitter.instruction("ret");                                             // resume the unwinder
        return;
    }
    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // save frame linkage
    emitter.instruction("mov x29, sp");                                         // establish the cleanup frame
    emitter.instruction("str x0, [sp, #16]");                                   // keep the guard record
    emitter.instruction("ldr x0, [x0, #32]");                                   // the cast value
    emitter.instruction("bl __rt_heap_free_safe");                              // free it (no-op for scratch or 0)
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the guard record
    emitter.instruction("ldr x0, [x9, #24]");                                   // the retained cell, or 0
    emitter.instruction("cbz x0, __rt_mixed_array_set_string_unwind_done");     // nothing to give back
    emitter.instruction("bl __rt_decref_mixed");                                // give the retained reference back
    emitter.label("__rt_mixed_array_set_string_unwind_done");
    emitter.instruction("ldp x29, x30, [sp], #32");                             // restore frame linkage
    emitter.instruction("ret");                                                 // resume the unwinder
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Reentrant retirement observes the replacement and cannot resume a stale slot store.
    #[test]
    fn mixed_indexed_overwrites_publish_before_protected_retirement_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_mixed_array_set(&mut emitter);
            let assembly = emitter.output();
            let overwrite = assembly.split_once("__rt_mixed_array_set_release_slot:").unwrap().1
                .split_once("__rt_mixed_array_set_skip_release:").unwrap().0;
            let store = if name == "linux-x86_64" { "mov QWORD PTR [r10 + 24 + r9 * 8], r11" }
                else { "str x11, [x12, x9, lsl #3]" };
            let cleanup = overwrite.find("__rt_cleanup_preserve_exception").unwrap();
            assert!(overwrite.find(store).unwrap() < cleanup, "{name}: {overwrite}");
            let after = &overwrite[cleanup..];
            assert!(after.contains("__rt_throw_current") && after.contains("__rt_mixed_array_set_done"), "{name}");
            assert!(!after.contains("[sp, #32]") && !after.contains("[rbp - 40]"),
                "{name}: no saved destination pointer remains valid after a destructor");
        }
    }
}
