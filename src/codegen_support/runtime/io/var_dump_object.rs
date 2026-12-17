//! Purpose:
//! Emits the `__rt_var_dump_object` family: the runtime walkers that render a PHP
//! `var_dump` OBJECT body — `object(C)#1 (n) {\n  ["p"]=>\n  int(1)\n}` — plus the
//! visited-pointer stack that turns a self-referential object graph into PHP's
//! `*RECURSION*` marker instead of an unbounded walk.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - `__rt_var_dump_value` (tag 6) in `super::var_dump_walk`, which is itself
//!   reached from the array/hash walkers and from the `var_dump` builtin for a
//!   top-level object.
//!
//! Key details:
//! - Property enumeration is driven by the per-class descriptor table
//!   `_class_vd_desc_ptrs[class_id]` emitted by
//!   `crate::codegen_support::runtime::data::user`. Layout: a property count at
//!   offset 0, then one 48-byte row per DECLARED property in layout order:
//!   `(key_ptr, key_len, byte_offset, value_tag, type_ptr, type_len)`. `key` is
//!   the text PHP prints between the `[` and `]`, already carrying the
//!   visibility annotation (`"p"`, `"p":protected`, `"p":"C":private`), so the
//!   walker never has to reason about visibility at runtime.
//! - DYNAMIC PROPERTIES are not descriptor rows. After the declared rows the walker
//!   appends the instance's dynamic-property hash (`__rt_obj_dump_dyn_props`, the
//!   same tail `get_object_vars()` copies) through `__rt_var_dump_hash`, so they
//!   render as `["name"]=>` in insertion order, and `__rt_vd_obj_count` adds the
//!   hash's entry count to `(n)`.
//! - Object layout (see `codegen::lower_inst::objects::emit_object_allocation`):
//!   class id at offset 0, then a UNIFORM 16-byte slot per property at
//!   `8 + index * 16` — low word = payload, high word = string length / the
//!   uninitialized-typed-property marker. The descriptor carries the byte offset
//!   outright so this walker never recomputes it.
//! - A typed property declared without a default carries
//!   `UNINITIALIZED_TYPED_PROPERTY_SENTINEL` (`0x7fff_ffff_ffff_fffd`) in its
//!   slot's HIGH word, the same marker `emit_typed_property_initialized_bool`
//!   tests. Such a property renders `uninitialized(TYPE)` and is EXCLUDED from
//!   the `(n)` count, matching PHP — which is why the count is computed at
//!   runtime by `__rt_vd_obj_count` rather than baked into the descriptor.
//! - THE `#N` OBJECT HANDLE: PHP's `object(C)#N` handle is real here. `#N` is read
//!   from `__rt_object_handle_of`, the SAME helper `spl_object_id()` calls, so the
//!   printed handle and `spl_object_id()` can never disagree. Handles are small
//!   dense integers starting at 1, and they are REUSED LIFO after an object dies,
//!   matching php-src. The pool, the direct-mapped side table that carries a handle
//!   without touching the allocator header or the property layout, and the exact
//!   ownership argument (it stores no pointers, so it can neither keep an object
//!   alive nor resurrect a freed one) all live in `runtime::objects::handles`.
//!   Handle 0 renders as `#0` and means the block never went through
//!   `__rt_object_handle_acquire` — a missed allocation site is meant to be
//!   glaring rather than silently plausible.
//! - CLOSURES CONSUME A HANDLE TOO, because in PHP a Closure IS an object:
//!   `$f = function () {}; var_dump(new P());` prints `object(P)#2`. elephc
//!   represents a closure as a callable DESCRIPTOR rather than a class-id-headed
//!   object, so `codegen::lower_inst::lower_closure_new` allocates a runtime
//!   descriptor for EVERY closure — including the capture-free ones that used to
//!   collapse to a static `.data` address — purely so the closure has heap storage
//!   whose lifetime can carry a handle. `__rt_callable_descriptor_release` frees
//!   that storage through `__rt_heap_free`, which is the same release chokepoint
//!   objects use, so a closure hands its handle back exactly when PHP destroys the
//!   Closure. `tests/var_dump_object_tests.rs` pins this against reference PHP.
//! - RECURSION GUARD: `_vd_seen` is a bounded stack of the object pointers
//!   currently being walked. `__rt_var_dump_value` consults it before opening an
//!   object; a hit — or a full stack — renders `*RECURSION*` and returns, so the
//!   walk always terminates. The stack is pushed/popped around the body only,
//!   so two SIBLING references to the same object still both render in full,
//!   exactly like PHP.
//! - Every helper here saves and restores the frame pointer and return address
//!   around its internal calls, matching the rest of the var_dump walkers; the
//!   leaf helpers (`__rt_vd_seen_*`, `__rt_vd_obj_desc`, `__rt_vd_obj_count`)
//!   make no calls at all and touch caller-saved scratch only.
//! - A reference property's count for `debug_zval_dump()` comes from `__rt_vd_owner_count`:
//!   a constructor-promoted by-reference property can hold a borrowed address with no heap
//!   header, which reports `BORROWED_REFERENCE_COUNT` instead.

use crate::codegen_support::sentinels::emit_deref_reference_property_slot;
use super::super::objects::emit_load_dump_dyn_hash;
use crate::codegen_support::abi;
use crate::codegen_support::sentinels::emit_branch_if_null_container;
use crate::codegen_support::sentinels::emit_resolve_tagged_scalar_property_tag;
use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Sets `_vd_ref_pending` when the property row in x0 (descriptor tag) / x1 (slot low word) is
/// reference-bound and its cell has more than one holder, which is when php's var_dump prints `&`
/// before the value (`$r = &$o->p; var_dump($o)`). `__rt_vd_pad` prints the marker on the value's
/// line, as for an array element. Runs on the row's raw tag (x0) and the slot address (x13), before
/// `resolve_property_payload` follows the cell and strips the storage flags. Clobbers x9/x10 only.
fn emit_flag_shared_reference_property_aarch64(emitter: &mut Emitter) {
    emitter.instruction("tbz x0, #8, __rt_vd_obj_ref_flagged");                 // a plain slot prints no marker
    emitter.instruction("ldr x9, [x13]");                                       // the slot holds the reference cell pointer
    emitter.instruction("ldr w9, [x9, #-12]");                                  // the reference cell's holder count
    emitter.instruction("cmp w9, #1");                                          // held by the property alone?
    emitter.instruction("b.ls __rt_vd_obj_ref_flagged");                        // a lone reference prints as a value
    abi::emit_symbol_address(emitter, "x9", "_vd_ref_pending");                 // flag the value line
    emitter.instruction("mov x10, #1");                                         // pending = true
    emitter.instruction("str x10, [x9]");                                       // `__rt_vd_pad` prints the `&`
    emitter.label("__rt_vd_obj_ref_flagged");
}

/// x86_64 variant of `emit_flag_shared_reference_property_aarch64` (raw tag in rdi, slot address in r10; clobbers r8).
fn emit_flag_shared_reference_property_x86_64(emitter: &mut Emitter) {
    emitter.instruction("test rdi, 0x100");                                     // is this a reference-bound slot?
    emitter.instruction("jz __rt_vd_obj_ref_flagged_x86");                      // a plain slot prints no marker
    emitter.instruction("mov r8, QWORD PTR [r10]");                             // the slot holds the reference cell pointer
    emitter.instruction("cmp DWORD PTR [r8 - 12], 1");                          // held by the property alone?
    emitter.instruction("jbe __rt_vd_obj_ref_flagged_x86");                     // a lone reference prints as a value
    abi::emit_symbol_address(emitter, "r8", "_vd_ref_pending");                 // flag the value line
    emitter.instruction("mov QWORD PTR [r8], 1");                              // `__rt_vd_pad` prints the `&`
    emitter.label("__rt_vd_obj_ref_flagged_x86");
}

/// Capacity of the `_vd_seen` visited-object stack, in pointers. Kept in sync
/// with the `.comm _vd_seen` reservation in `runtime::data::fixed`.
const VD_SEEN_CAPACITY: u64 = 256;

/// Byte width of one `_class_vd_desc_*` property row.
const VD_DESC_ROW_BYTES: u64 = 48;

/// The count `debug_zval_dump()` prints for a reference property whose slot borrows storage
/// it does not own (a constructor-promoted by-reference property): the property and the
/// variable it aliases, the only two owners the compiler allows such storage (it rejects
/// binding already reference-bound storage to another promoted property).
const BORROWED_REFERENCE_COUNT: u64 = 2;

/// Materializes the uninitialized-typed-property sentinel into an AArch64 register.
///
/// The value (`0x7fff_ffff_ffff_fffd`) needs the full four-halfword `movz`/`movk`
/// sequence; it must match `codegen_support::sentinels::
/// UNINITIALIZED_TYPED_PROPERTY_SENTINEL` exactly or an initialized property
/// would be misread as uninitialized.
fn emit_uninit_sentinel_aarch64(emitter: &mut Emitter, reg: &str) {
    emitter.instruction(&format!("movz {}, #0xfffd", reg));                     // low halfword of the uninitialized-typed-property sentinel
    emitter.instruction(&format!("movk {}, #0xffff, lsl #16", reg));            // second halfword of the uninitialized sentinel
    emitter.instruction(&format!("movk {}, #0xffff, lsl #32", reg));            // third halfword of the uninitialized sentinel
    emitter.instruction(&format!("movk {}, #0x7fff, lsl #48", reg));            // top halfword of the uninitialized sentinel
}

/// `__rt_vd_seen_find`: report whether an object pointer is already being walked.
///
/// Input: AArch64 x0 / x86_64 rdi = object pointer.
/// Output: AArch64 x0 / x86_64 rax = 1 when the pointer is on the visited stack
/// OR the stack is full, 0 otherwise. Treating a full stack as a hit is what
/// bounds the walk: the caller renders `*RECURSION*` and stops descending.
pub fn emit_vd_seen_find(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_vd_seen_find_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: vd_seen_find ---");
    emitter.label_global("__rt_vd_seen_find");

    abi::emit_symbol_address(emitter, "x9", "_vd_seen_n");                      // resolve the visited-stack depth counter
    emitter.instruction("ldr x10, [x9]");                                       // load the current visited-stack depth
    emitter.instruction(&format!("cmp x10, #{}", VD_SEEN_CAPACITY));            // is the visited stack already full?
    emitter.instruction("b.ge __rt_vd_seen_find_hit");                          // a full stack reports a hit so the walk terminates
    abi::emit_symbol_address(emitter, "x11", "_vd_seen");                       // resolve the visited-pointer stack base
    emitter.instruction("mov x12, #0");                                         // start the scan at the bottom of the stack

    emitter.label("__rt_vd_seen_find_loop");
    emitter.instruction("cmp x12, x10");                                        // scanned every live entry?
    emitter.instruction("b.ge __rt_vd_seen_find_miss");                         // the pointer is not currently being walked
    emitter.instruction("ldr x13, [x11, x12, lsl #3]");                         // load the visited pointer at this depth
    emitter.instruction("cmp x13, x0");                                         // does it match the candidate object?
    emitter.instruction("b.eq __rt_vd_seen_find_hit");                          // already on the walk stack → recursion
    emitter.instruction("add x12, x12, #1");                                    // advance to the next visited entry
    emitter.instruction("b __rt_vd_seen_find_loop");                            // continue scanning

    emitter.label("__rt_vd_seen_find_hit");
    emitter.instruction("mov x0, #1");                                          // report recursion (or exhausted guard capacity)
    emitter.instruction("ret");                                                 // return to caller

    emitter.label("__rt_vd_seen_find_miss");
    emitter.instruction("mov x0, #0");                                          // the object is safe to descend into
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the Linux x86_64 visited-object lookup helper.
fn emit_vd_seen_find_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: vd_seen_find ---");
    emitter.label_global("__rt_vd_seen_find");

    abi::emit_symbol_address(emitter, "r9", "_vd_seen_n");                      // resolve the visited-stack depth counter
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the current visited-stack depth
    emitter.instruction(&format!("cmp r10, {}", VD_SEEN_CAPACITY));             // is the visited stack already full?
    emitter.instruction("jge __rt_vd_seen_find_hit_x86");                       // a full stack reports a hit so the walk terminates
    abi::emit_symbol_address(emitter, "r11", "_vd_seen");                       // resolve the visited-pointer stack base
    emitter.instruction("xor rcx, rcx");                                        // start the scan at the bottom of the stack

    emitter.label("__rt_vd_seen_find_loop_x86");
    emitter.instruction("cmp rcx, r10");                                        // scanned every live entry?
    emitter.instruction("jge __rt_vd_seen_find_miss_x86");                      // the pointer is not currently being walked
    emitter.instruction("mov rax, QWORD PTR [r11 + rcx * 8]");                  // load the visited pointer at this depth
    emitter.instruction("cmp rax, rdi");                                        // does it match the candidate object?
    emitter.instruction("je __rt_vd_seen_find_hit_x86");                        // already on the walk stack → recursion
    emitter.instruction("add rcx, 1");                                          // advance to the next visited entry
    emitter.instruction("jmp __rt_vd_seen_find_loop_x86");                      // continue scanning

    emitter.label("__rt_vd_seen_find_hit_x86");
    emitter.instruction("mov rax, 1");                                          // report recursion (or exhausted guard capacity)
    emitter.instruction("ret");                                                 // return to caller

    emitter.label("__rt_vd_seen_find_miss_x86");
    emitter.instruction("xor rax, rax");                                        // the object is safe to descend into
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_vd_seen_push`: record an object pointer as being walked.
///
/// Silently drops the entry when the stack is full — `__rt_vd_seen_find` already
/// refuses to descend at that depth, so the pop below can never underflow.
/// Input: AArch64 x0 / x86_64 rdi = object pointer.
pub fn emit_vd_seen_push(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emitter.blank();
        emitter.comment("--- runtime: vd_seen_push ---");
        emitter.label_global("__rt_vd_seen_push");
        abi::emit_symbol_address(emitter, "r9", "_vd_seen_n");                  // resolve the visited-stack depth counter
        emitter.instruction("mov r10, QWORD PTR [r9]");                         // load the current visited-stack depth
        emitter.instruction(&format!("cmp r10, {}", VD_SEEN_CAPACITY));         // is there room for another entry?
        emitter.instruction("jge __rt_vd_seen_push_done_x86");                  // a full stack is already refusing to descend
        abi::emit_symbol_address(emitter, "r11", "_vd_seen");                   // resolve the visited-pointer stack base
        emitter.instruction("mov QWORD PTR [r11 + r10 * 8], rdi");              // store the object pointer at the top of the stack
        emitter.instruction("add r10, 1");                                      // grow the visited-stack depth
        emitter.instruction("mov QWORD PTR [r9], r10");                         // publish the new depth
        emitter.label("__rt_vd_seen_push_done_x86");
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: vd_seen_push ---");
    emitter.label_global("__rt_vd_seen_push");
    abi::emit_symbol_address(emitter, "x9", "_vd_seen_n");                      // resolve the visited-stack depth counter
    emitter.instruction("ldr x10, [x9]");                                       // load the current visited-stack depth
    emitter.instruction(&format!("cmp x10, #{}", VD_SEEN_CAPACITY));            // is there room for another entry?
    emitter.instruction("b.ge __rt_vd_seen_push_done");                         // a full stack is already refusing to descend
    abi::emit_symbol_address(emitter, "x11", "_vd_seen");                       // resolve the visited-pointer stack base
    emitter.instruction("str x0, [x11, x10, lsl #3]");                          // store the object pointer at the top of the stack
    emitter.instruction("add x10, x10, #1");                                    // grow the visited-stack depth
    emitter.instruction("str x10, [x9]");                                       // publish the new depth
    emitter.label("__rt_vd_seen_push_done");
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_vd_seen_pop`: drop the innermost visited-object entry. Takes no arguments.
///
/// Clamps at zero so an unbalanced pop can never make the depth negative and turn
/// the next `__rt_vd_seen_find` scan into an out-of-bounds read.
pub fn emit_vd_seen_pop(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emitter.blank();
        emitter.comment("--- runtime: vd_seen_pop ---");
        emitter.label_global("__rt_vd_seen_pop");
        abi::emit_symbol_address(emitter, "r9", "_vd_seen_n");                  // resolve the visited-stack depth counter
        emitter.instruction("mov r10, QWORD PTR [r9]");                         // load the current visited-stack depth
        emitter.instruction("cmp r10, 0");                                      // is the stack already empty?
        emitter.instruction("jle __rt_vd_seen_pop_done_x86");                   // clamp at zero rather than underflow
        emitter.instruction("sub r10, 1");                                      // leave the innermost object
        emitter.instruction("mov QWORD PTR [r9], r10");                         // publish the new depth
        emitter.label("__rt_vd_seen_pop_done_x86");
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: vd_seen_pop ---");
    emitter.label_global("__rt_vd_seen_pop");
    abi::emit_symbol_address(emitter, "x9", "_vd_seen_n");                      // resolve the visited-stack depth counter
    emitter.instruction("ldr x10, [x9]");                                       // load the current visited-stack depth
    emitter.instruction("cmp x10, #0");                                         // is the stack already empty?
    emitter.instruction("b.le __rt_vd_seen_pop_done");                          // clamp at zero rather than underflow
    emitter.instruction("sub x10, x10, #1");                                    // leave the innermost object
    emitter.instruction("str x10, [x9]");                                       // publish the new depth
    emitter.label("__rt_vd_seen_pop_done");
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_vd_obj_desc`: resolve an object's var_dump property descriptor.
///
/// Bounds-checks the header class id against `_class_gc_desc_count` (the shared
/// class-id table extent) so a stale or synthetic id lands on the empty
/// `_class_vd_desc_missing` descriptor instead of reading past the table.
/// Input: AArch64 x0 / x86_64 rdi = object pointer.
/// Output: AArch64 x0 / x86_64 rax = descriptor pointer.
pub fn emit_vd_obj_desc(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emitter.blank();
        emitter.comment("--- runtime: vd_obj_desc ---");
        emitter.label_global("__rt_vd_obj_desc");
        emitter.instruction("mov r9, QWORD PTR [rdi]");                         // load the runtime class id from the object header
        abi::emit_local_symbol_address(emitter, "r10", "_class_gc_desc_count"); // resolve the class-id table extent
        emitter.instruction("mov r10, QWORD PTR [r10]");                        // load the number of registered class ids
        emitter.instruction("cmp r9, r10");                                     // is the class id within the descriptor table?
        emitter.instruction("jae __rt_vd_obj_desc_missing_x86");                // out-of-range ids fall back to the empty descriptor
        abi::emit_local_symbol_address(emitter, "r11", "_class_vd_desc_ptrs");  // resolve the per-class descriptor pointer table
        emitter.instruction("mov rax, QWORD PTR [r11 + r9 * 8]");               // load this class's var_dump descriptor
        emitter.instruction("test rax, rax");                                   // a runtime class id may leave a null descriptor slot
        emitter.instruction("jz __rt_vd_obj_desc_missing_x86");                 // fall back to the empty descriptor
        emitter.instruction("ret");                                             // return to caller
        emitter.label("__rt_vd_obj_desc_missing_x86");
        abi::emit_local_symbol_address(emitter, "rax", "_class_vd_desc_missing");     // fall back to the zero-property descriptor
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: vd_obj_desc ---");
    emitter.label_global("__rt_vd_obj_desc");
    emitter.instruction("ldr x9, [x0]");                                        // load the runtime class id from the object header
    abi::emit_local_symbol_address(emitter, "x10", "_class_gc_desc_count");     // resolve the class-id table extent
    emitter.instruction("ldr x10, [x10]");                                      // load the number of registered class ids
    emitter.instruction("cmp x9, x10");                                         // is the class id within the descriptor table?
    emitter.instruction("b.hs __rt_vd_obj_desc_missing");                       // out-of-range ids fall back to the empty descriptor
    abi::emit_local_symbol_address(emitter, "x11", "_class_vd_desc_ptrs");      // resolve the per-class descriptor pointer table
    emitter.instruction("ldr x0, [x11, x9, lsl #3]");                           // load this class's var_dump descriptor
    emitter.instruction("cbz x0, __rt_vd_obj_desc_missing");                    // a runtime class id may leave a null descriptor slot
    emitter.instruction("ret");                                                 // return to caller
    emitter.label("__rt_vd_obj_desc_missing");
    abi::emit_local_symbol_address(emitter, "x0", "_class_vd_desc_missing");    // fall back to the zero-property descriptor
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_vd_obj_count`: count an object's INITIALIZED declared properties plus
/// its dynamic properties.
///
/// PHP's `object(C)#id (n)` header counts only properties that hold a value: a
/// typed property declared without a default is listed in the body as
/// `uninitialized(T)` but excluded from `n`. The descriptor's static property
/// count is therefore not usable directly, and this scan of every slot's
/// uninitialized marker is what produces PHP's `n`. The dynamic-property hash's
/// entry count is added on top, read inline so the helper stays a leaf.
///
/// Input: AArch64 x0 / x86_64 rdi = object pointer.
/// Output: AArch64 x0 / x86_64 rax = initialized property count.
pub fn emit_vd_obj_count(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_vd_obj_count_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: vd_obj_count ---");
    emitter.label_global("__rt_vd_obj_count");

    // A stdClass declares nothing: its properties live in the hash at obj+8 (see
    // `runtime::objects::stdclass`), so its count is that hash's entry count.
    // x11, not x9: the symbol load below materializes its address in x9.
    emitter.instruction("ldr x11, [x0]");                                       // load the runtime class id from the object header
    abi::emit_load_symbol_to_reg(emitter, "x10", "_stdclass_class_id", 0);      // load the compile-time stdClass class id
    emitter.instruction("cmp x11, x10");                                        // is this a stdClass instance?
    emitter.instruction("b.ne __rt_vd_obj_count_declared");                     // declared classes tally their slots
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the dynamic-property hash
    emit_branch_if_null_container(emitter, "x0", "x10", "__rt_vd_obj_count_none");
    emitter.instruction("b __rt_hash_count");                                   // tail-call: the hash entry count is the property count
    emitter.label("__rt_vd_obj_count_declared");
    emitter.instruction("mov x1, x0");                                          // keep the object pointer for slot addressing
    emitter.instruction("ldr x9, [x0]");                                        // load the runtime class id from the object header
    emitter.instruction("cmn x9, #2");                                          // class id -2 marks an incomplete object
    emitter.instruction("b.eq __rt_vd_obj_count_incomplete");                   // count the synthetic name plus opaque properties
    abi::emit_local_symbol_address(emitter, "x10", "_class_gc_desc_count");     // resolve the class-id table extent
    emitter.instruction("ldr x10, [x10]");                                      // load the number of registered class ids
    emitter.instruction("cmp x9, x10");                                         // is the class id within the descriptor table?
    emitter.instruction("b.hs __rt_vd_obj_count_none");                         // an unknown class reports zero properties
    abi::emit_local_symbol_address(emitter, "x11", "_class_vd_desc_ptrs");      // resolve the per-class descriptor pointer table
    emitter.instruction("ldr x2, [x11, x9, lsl #3]");                           // load this class's var_dump descriptor
    emitter.instruction("cbz x2, __rt_vd_obj_count_none");                      // a runtime class id may leave a null descriptor slot
    emitter.instruction("ldr x3, [x2]");                                        // load the declared property count
    emitter.instruction("mov x4, #0");                                          // property index = 0
    emitter.instruction("mov x5, #0");                                          // initialized property tally = 0
    emit_uninit_sentinel_aarch64(emitter, "x6");                                // materialize the uninitialized-property marker

    emitter.label("__rt_vd_obj_count_loop");
    emitter.instruction("cmp x4, x3");                                          // inspected every declared property?
    emitter.instruction("b.ge __rt_vd_obj_count_done");                         // tally complete
    emitter.instruction(&format!("mov x7, #{}", VD_DESC_ROW_BYTES));            // each descriptor row occupies 48 bytes
    emitter.instruction("mul x7, x4, x7");                                      // byte offset of this property's descriptor row
    emitter.instruction("add x7, x2, x7");                                      // advance into the descriptor
    emitter.instruction("add x7, x7, #8");                                      // skip the leading property-count word
    emitter.instruction("ldr x8, [x7, #16]");                                   // load the property's byte offset within the object
    emitter.instruction("add x8, x1, x8");                                      // resolve the absolute property slot address
    emitter.instruction("ldr x10, [x7, #24]");                                  // load the descriptor's logical tag and native storage flags
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "x8", "x10", "x9", "__rt_vd_obj_count_slot");
    emitter.instruction("mov x8, x9");                                          // count using the marker selected by physical storage
    emitter.instruction("cmp x8, x6");                                          // is this property still uninitialized?
    emitter.instruction("b.eq __rt_vd_obj_count_skip");                         // PHP excludes uninitialized properties from `n`
    emitter.instruction("add x5, x5, #1");                                      // count this initialized property
    emitter.label("__rt_vd_obj_count_skip");
    emitter.instruction("add x4, x4, #1");                                      // advance to the next declared property
    emitter.instruction("b __rt_vd_obj_count_loop");                            // continue tallying

    emitter.label("__rt_vd_obj_count_done");
    // -- PHP's `(n)` also counts every dynamic property the body appends --
    emitter.instruction("ldr x9, [x1]");                                        // reload the class id after marker probes reused its scratch register
    emit_load_dump_dyn_hash(emitter, "x1", "x9", "x12", "x13", "__rt_vd_obj_count_ret");
    emitter.instruction("ldr x12, [x12]");                                      // load the dynamic-property hash entry count
    emitter.instruction("add x5, x5, x12");                                     // count every dynamic property too
    emitter.label("__rt_vd_obj_count_ret");
    emitter.instruction("mov x0, x5");                                          // return the initialized property count
    emitter.instruction("ret");                                                 // return to caller

    emitter.label("__rt_vd_obj_count_incomplete");
    emitter.instruction("ldr x9, [x1, #24]");                                   // opaque property hash
    emitter.instruction("cbz x9, __rt_vd_obj_count_incomplete_one");            // no properties still has the synthetic name
    emitter.instruction("ldr x0, [x9]");                                        // property hash entry count
    emitter.instruction("add x0, x0, #1");                                      // plus __PHP_Incomplete_Class_Name
    emitter.instruction("ret");                                                 // return the complete count
    emitter.label("__rt_vd_obj_count_incomplete_one");
    emitter.instruction("mov x0, #1");                                          // just the synthetic name row
    emitter.instruction("ret");                                                 // return to caller

    emitter.label("__rt_vd_obj_count_none");
    emitter.instruction("mov x0, #0");                                          // an unknown class dumps an empty body
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the Linux x86_64 initialized-property tally helper.
fn emit_vd_obj_count_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: vd_obj_count ---");
    emitter.label_global("__rt_vd_obj_count");

    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // load the runtime class id from the object header
    abi::emit_load_symbol_to_reg(emitter, "r10", "_stdclass_class_id", 0);      // load the compile-time stdClass class id
    emitter.instruction("cmp r9, r10");                                         // is this a stdClass instance?
    emitter.instruction("jne __rt_vd_obj_count_declared_x86");                  // declared classes tally their slots
    emitter.instruction("mov rax, QWORD PTR [rdi + 8]");                        // load the dynamic-property hash
    emit_branch_if_null_container(emitter, "rax", "r10", "__rt_vd_obj_count_none_x86");
    emitter.instruction("mov rdi, rax");                                        // hash pointer → hash_count argument
    emitter.instruction("jmp __rt_hash_count");                                 // tail-call: the hash entry count is the property count
    emitter.label("__rt_vd_obj_count_declared_x86");
    emitter.instruction("cmp r9, -2");                                          // class id -2 marks an incomplete object
    emitter.instruction("je __rt_vd_obj_count_incomplete_x86");                 // count the synthetic name plus opaque properties
    abi::emit_local_symbol_address(emitter, "r10", "_class_gc_desc_count");     // resolve the class-id table extent
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the number of registered class ids
    emitter.instruction("cmp r9, r10");                                         // is the class id within the descriptor table?
    emitter.instruction("jae __rt_vd_obj_count_none_x86");                      // an unknown class reports zero properties
    abi::emit_local_symbol_address(emitter, "r11", "_class_vd_desc_ptrs");      // resolve the per-class descriptor pointer table
    emitter.instruction("mov rsi, QWORD PTR [r11 + r9 * 8]");                   // load this class's var_dump descriptor
    emitter.instruction("test rsi, rsi");                                       // a runtime class id may leave a null descriptor slot
    emitter.instruction("jz __rt_vd_obj_count_none_x86");                       // report an empty body instead of dereferencing null
    emitter.instruction("mov rdx, QWORD PTR [rsi]");                            // load the declared property count
    emitter.instruction("xor rcx, rcx");                                        // property index = 0
    emitter.instruction("xor rax, rax");                                        // initialized property tally = 0
    emitter.instruction("movabs r8, 0x7ffffffffffffffd");                       // materialize the uninitialized-property marker

    emitter.label("__rt_vd_obj_count_loop_x86");
    emitter.instruction("cmp rcx, rdx");                                        // inspected every declared property?
    emitter.instruction("jge __rt_vd_obj_count_done_x86");                      // tally complete
    emitter.instruction("mov r10, rcx");                                        // copy the index for row-offset scaling
    emitter.instruction(&format!("imul r10, r10, {}", VD_DESC_ROW_BYTES));      // each descriptor row occupies 48 bytes
    emitter.instruction("add r10, rsi");                                        // advance into the descriptor
    emitter.instruction("add r10, 8");                                          // skip the leading property-count word
    emitter.instruction("mov r11, QWORD PTR [r10 + 24]");                       // load the descriptor's logical tag and native storage flags
    emitter.instruction("mov r10, QWORD PTR [r10 + 16]");                       // load the property's byte offset within the object
    emitter.instruction("add r10, rdi");                                        // resolve the absolute property slot address
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "r10", "r11", "r9", "__rt_vd_obj_count_slot");
    emitter.instruction("mov r10, r9");                                         // count using the marker selected by physical storage
    emitter.instruction("cmp r10, r8");                                         // is this property still uninitialized?
    emitter.instruction("je __rt_vd_obj_count_skip_x86");                       // PHP excludes uninitialized properties from `n`
    emitter.instruction("add rax, 1");                                          // count this initialized property
    emitter.label("__rt_vd_obj_count_skip_x86");
    emitter.instruction("add rcx, 1");                                          // advance to the next declared property
    emitter.instruction("jmp __rt_vd_obj_count_loop_x86");                      // continue tallying

    emitter.label("__rt_vd_obj_count_done_x86");
    // -- PHP's `(n)` also counts every dynamic property the body appends --
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // reload the class id after marker probes reused its scratch register
    emit_load_dump_dyn_hash(emitter, "rdi", "r9", "r10", "r11", "__rt_vd_obj_count_ret_x86");
    emitter.instruction("add rax, QWORD PTR [r10]");                            // count every dynamic property too
    emitter.label("__rt_vd_obj_count_ret_x86");
    emitter.instruction("ret");                                                 // return the initialized property count in rax

    emitter.label("__rt_vd_obj_count_incomplete_x86");
    emitter.instruction("mov rax, QWORD PTR [rdi + 24]");                       // opaque property hash
    emitter.instruction("test rax, rax");                                       // no properties?
    emitter.instruction("jz __rt_vd_obj_count_incomplete_one_x86");             // the synthetic name row still exists
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // property hash entry count
    emitter.instruction("add rax, 1");                                          // plus __PHP_Incomplete_Class_Name
    emitter.instruction("ret");                                                 // return the complete count
    emitter.label("__rt_vd_obj_count_incomplete_one_x86");
    emitter.instruction("mov eax, 1");                                          // just the synthetic name row
    emitter.instruction("ret");                                                 // return to caller

    emitter.label("__rt_vd_obj_count_none_x86");
    emitter.instruction("xor rax, rax");                                        // an unknown class dumps an empty body
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_var_dump_open_object`: emit `<indent>object(NAME) (COUNT) {\n`.
///
/// The class name comes from the shared `_class_name_entries` `(ptr, len)` table
/// that `get_class()` reads, so a class renders under exactly one spelling. There
/// is deliberately NO `#id` between the name and the count — see the module
/// preamble.
/// Input: AArch64 x0 / x86_64 rdi = object pointer.
pub fn emit_var_dump_open_object(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_var_dump_open_object_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: var_dump_open_object ---");
    emitter.label_global("__rt_var_dump_open_object");

    // Thin wrapper: count the initialized declared properties, then share the header
    // writer with the `__debugInfo()` path, which supplies its own entry count.
    emitter.instruction("sub sp, sp, #32");                                     // allocate the wrapper frame
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the wrapper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // keep the object pointer across the count call
    emitter.instruction("bl __rt_vd_obj_count");                                // x0 = number of initialized properties
    emitter.instruction("mov x1, x0");                                          // property count → header writer
    emitter.instruction("ldr x0, [sp, #0]");                                    // object pointer → header writer
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the wrapper frame
    emitter.instruction("b __rt_var_dump_open_object_n");                       // tail-call the shared header writer

    emitter.blank();
    emitter.comment("--- runtime: var_dump_open_object_n ---");
    emitter.label_global("__rt_var_dump_open_object_n");

    // Frame (48 bytes): [0] object ptr, [8] entry count, [32] saved x29, [40] saved x30.
    emitter.instruction("sub sp, sp, #48");                                     // allocate the object-header frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the object-header frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the object pointer across the writes
    emitter.instruction("str x1, [sp, #8]");                                    // save the entry count printed in the header

    emitter.instruction("bl __rt_vd_pad");                                      // indent the object header line
    abi::emit_symbol_address(emitter, "x1", "_vd_object_prefix");               // load the `object(` prefix
    emitter.instruction("mov x2, #7");                                          // len("object(") = 7
    emitter.instruction("bl __rt_vd_write");                                    // write `object(`

    // -- class name from the shared class-id → (name ptr, name len) table --
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the object pointer
    emitter.instruction("ldr x9, [x9]");                                        // load the runtime class id from the object header
    abi::emit_symbol_address(emitter, "x12", "_ffi_cdata_class_id");            // resolve the FFI CData class id
    emitter.instruction("ldr x12, [x12]");                                      // load the FFI CData class id (or -1)
    emitter.instruction("cmp x9, x12");                                         // is this object an FFI CData?
    emitter.instruction("b.eq __rt_vd_open_obj_cdata");                         // render the CData type name
    abi::emit_symbol_address(emitter, "x12", "_ffi_ctype_class_id");            // resolve the FFI CType class id
    emitter.instruction("ldr x12, [x12]");                                      // load the FFI CType class id (or -1)
    emitter.instruction("cmp x9, x12");                                         // is this object an FFI CType?
    emitter.instruction("b.eq __rt_vd_open_obj_ctype");                         // render the CType type name
    emitter.instruction("b __rt_vd_open_obj_regular");                          // ordinary classes keep their name
    emitter.label("__rt_vd_open_obj_cdata");
    abi::emit_symbol_address(emitter, "x12", "_ffi_cdata_type_name_offset");    // resolve the CData type-name slot offset
    emitter.instruction("ldr x12, [x12]");                                      // load the slot offset (0 without FFI)
    emitter.instruction("cbz x12, __rt_vd_open_obj_regular");                   // no FFI surface: ordinary name
    emitter.instruction("ldr x11, [sp, #0]");                                   // reload the object pointer
    emitter.instruction("add x11, x11, x12");                                   // address this object's type-name slot
    emitter.instruction("ldr x1, [x11]");                                       // load the type-name string pointer
    emitter.instruction("ldr x2, [x11, #8]");                                   // load the type-name string length
    emitter.instruction("b __rt_vd_open_obj_name");                             // write `FFI\\CData:<type>`
    emitter.label("__rt_vd_open_obj_ctype");
    abi::emit_symbol_address(emitter, "x12", "_ffi_ctype_type_name_offset");    // resolve the CType type-name slot offset
    emitter.instruction("ldr x12, [x12]");                                      // load the slot offset (0 without FFI)
    emitter.instruction("cbz x12, __rt_vd_open_obj_regular");                   // no FFI surface: ordinary name
    emitter.instruction("ldr x11, [sp, #0]");                                   // reload the object pointer
    emitter.instruction("add x11, x11, x12");                                   // address this object's type-name slot
    emitter.instruction("ldr x1, [x11]");                                       // load the type-name string pointer
    emitter.instruction("ldr x2, [x11, #8]");                                   // load the type-name string length
    emitter.instruction("b __rt_vd_open_obj_name");                             // write `FFI\\CType:<type>`
    emitter.label("__rt_vd_open_obj_regular");
    emitter.instruction("cmn x9, #2");                                          // class id -2 marks an incomplete object
    emitter.instruction("b.eq __rt_vd_open_obj_incomplete");                    // render the synthetic internal class name
    abi::emit_local_symbol_address(emitter, "x10", "_class_name_count");        // resolve the class-name table extent
    emitter.instruction("ldr x10, [x10]");                                      // load the number of named class ids
    emitter.instruction("cmp x9, x10");                                         // is the class id within the name table?
    emitter.instruction("b.hs __rt_vd_open_obj_anon");                          // an unknown class id writes no name
    abi::emit_local_symbol_address(emitter, "x11", "_class_name_entries");      // resolve the class-name entry table
    emitter.instruction("add x11, x11, x9, lsl #4");                            // each entry is a 16-byte (ptr, len) pair
    emitter.instruction("ldr x1, [x11]");                                       // load the class-name pointer
    emitter.instruction("ldr x2, [x11, #8]");                                   // load the class-name length
    emitter.instruction("b __rt_vd_open_obj_name");                             // write the resolved name
    emitter.label("__rt_vd_open_obj_anon");
    abi::emit_local_symbol_address(emitter, "x1", "_class_name_missing");       // fall back to the empty class-name slot
    emitter.instruction("mov x2, #0");                                          // a zero-length write emits nothing
    emitter.instruction("b __rt_vd_open_obj_name");                             // write the empty name slot
    emitter.label("__rt_vd_open_obj_incomplete");
    abi::emit_local_symbol_address(emitter, "x1", "_incomplete_class_name");    // __PHP_Incomplete_Class
    emitter.instruction("mov x2, #22");                                         // byte length of __PHP_Incomplete_Class
    emitter.label("__rt_vd_open_obj_name");
    emitter.instruction("bl __rt_vd_write");                                    // write the class name

    abi::emit_symbol_address(emitter, "x1", "_vd_object_mid");                  // load the `)#` handle separator
    emitter.instruction("mov x2, #2");                                          // len(")#") = 2
    emitter.instruction("bl __rt_vd_write");                                    // write `)#`

    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object pointer
    emitter.instruction("bl __rt_object_handle_of");                            // x0 = this object's PHP handle (same value spl_object_id returns)
    emitter.instruction("bl __rt_itoa");                                        // x1=digits ptr, x2=digits len
    emitter.instruction("bl __rt_vd_write");                                    // write the object handle digits

    abi::emit_symbol_address(emitter, "x1", "_vd_object_count_open");           // load the ` (` property-count opener
    emitter.instruction("mov x2, #2");                                          // len(" (") = 2
    emitter.instruction("bl __rt_vd_write");                                    // write ` (`

    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the entry count
    emitter.instruction("bl __rt_itoa");                                        // x1=digits ptr, x2=digits len
    emitter.instruction("bl __rt_vd_write");                                    // write the property count digits

    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object pointer
    emitter.instruction("bl __rt_vd_open_brace");                               // `) {\n`, or debug_zval_dump()'s ` refcount(N){`

    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the object-header frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the Linux x86_64 object-header helper.
fn emit_var_dump_open_object_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: var_dump_open_object ---");
    emitter.label_global("__rt_var_dump_open_object");

    // Thin wrapper: count the initialized declared properties, then share the header
    // writer with the `__debugInfo()` path, which supplies its own entry count.
    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the wrapper frame pointer
    emitter.instruction("sub rsp, 16");                                         // allocate the wrapper frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the object pointer across the count call
    emitter.instruction("call __rt_vd_obj_count");                              // rax = number of initialized properties
    emitter.instruction("mov rsi, rax");                                        // property count → header writer
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // object pointer → header writer
    emitter.instruction("add rsp, 16");                                         // release the wrapper frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("jmp __rt_var_dump_open_object_n");                     // tail-call the shared header writer

    emitter.blank();
    emitter.comment("--- runtime: var_dump_open_object_n ---");
    emitter.label_global("__rt_var_dump_open_object_n");

    // rbp-relative frame: [-8] object ptr, [-16] entry count.
    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the object-header frame pointer
    emitter.instruction("sub rsp, 16");                                         // allocate the object-header frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the object pointer across the writes
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the entry count printed in the header

    emitter.instruction("call __rt_vd_pad");                                    // indent the object header line
    abi::emit_symbol_address(emitter, "rsi", "_vd_object_prefix");              // load the `object(` prefix
    emitter.instruction("mov edx, 7");                                          // len("object(") = 7
    emitter.instruction("call __rt_vd_write");                                  // write `object(`

    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the object pointer
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // load the runtime class id from the object header
    abi::emit_symbol_address(emitter, "r10", "_ffi_cdata_class_id");            // resolve the FFI CData class id
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the FFI CData class id (or -1)
    emitter.instruction("cmp r9, r10");                                         // is this object an FFI CData?
    emitter.instruction("je __rt_vd_open_obj_cdata_x86");                       // render the CData type name
    abi::emit_symbol_address(emitter, "r10", "_ffi_ctype_class_id");            // resolve the FFI CType class id
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the FFI CType class id (or -1)
    emitter.instruction("cmp r9, r10");                                         // is this object an FFI CType?
    emitter.instruction("je __rt_vd_open_obj_ctype_x86");                       // render the CType type name
    emitter.instruction("jmp __rt_vd_open_obj_regular_x86");                    // ordinary classes keep their name
    emitter.label("__rt_vd_open_obj_cdata_x86");
    abi::emit_symbol_address(emitter, "r10", "_ffi_cdata_type_name_offset");    // resolve the CData type-name slot offset
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the slot offset (0 without FFI)
    emitter.instruction("test r10, r10");                                       // is there a type-name slot?
    emitter.instruction("je __rt_vd_open_obj_regular_x86");                     // no FFI surface: ordinary name
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the object pointer
    emitter.instruction("add r11, r10");                                        // address this object's type-name slot
    emitter.instruction("mov rsi, QWORD PTR [r11]");                            // load the type-name string pointer
    emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                        // load the type-name string length
    emitter.instruction("jmp __rt_vd_open_obj_name_x86");                       // write `FFI\\CData:<type>`
    emitter.label("__rt_vd_open_obj_ctype_x86");
    abi::emit_symbol_address(emitter, "r10", "_ffi_ctype_type_name_offset");    // resolve the CType type-name slot offset
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the slot offset (0 without FFI)
    emitter.instruction("test r10, r10");                                       // is there a type-name slot?
    emitter.instruction("je __rt_vd_open_obj_regular_x86");                     // no FFI surface: ordinary name
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the object pointer
    emitter.instruction("add r11, r10");                                        // address this object's type-name slot
    emitter.instruction("mov rsi, QWORD PTR [r11]");                            // load the type-name string pointer
    emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                        // load the type-name string length
    emitter.instruction("jmp __rt_vd_open_obj_name_x86");                       // write `FFI\\CType:<type>`
    emitter.label("__rt_vd_open_obj_regular_x86");
    emitter.instruction("cmp r9, -2");                                          // class id -2 marks an incomplete object
    emitter.instruction("je __rt_vd_open_obj_incomplete_x86");                  // render the synthetic internal class name
    abi::emit_local_symbol_address(emitter, "r10", "_class_name_count");        // resolve the class-name table extent
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the number of named class ids
    emitter.instruction("cmp r9, r10");                                         // is the class id within the name table?
    emitter.instruction("jae __rt_vd_open_obj_anon_x86");                       // an unknown class id writes no name
    abi::emit_local_symbol_address(emitter, "r11", "_class_name_entries");      // resolve the class-name entry table
    emitter.instruction("imul r9, r9, 16");                                     // each entry is a 16-byte (ptr, len) pair
    emitter.instruction("add r11, r9");                                         // advance to this class's entry
    emitter.instruction("mov rsi, QWORD PTR [r11]");                            // load the class-name pointer
    emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                        // load the class-name length
    emitter.instruction("jmp __rt_vd_open_obj_name_x86");                       // write the resolved name
    emitter.label("__rt_vd_open_obj_anon_x86");
    abi::emit_local_symbol_address(emitter, "rsi", "_class_name_missing");      // fall back to the empty class-name slot
    emitter.instruction("xor rdx, rdx");                                        // a zero-length write emits nothing
    emitter.instruction("jmp __rt_vd_open_obj_name_x86");                       // write the empty name slot
    emitter.label("__rt_vd_open_obj_incomplete_x86");
    abi::emit_local_symbol_address(emitter, "rsi", "_incomplete_class_name");   // __PHP_Incomplete_Class
    emitter.instruction("mov edx, 22");                                         // byte length of __PHP_Incomplete_Class
    emitter.label("__rt_vd_open_obj_name_x86");
    emitter.instruction("call __rt_vd_write");                                  // write the class name

    abi::emit_symbol_address(emitter, "rsi", "_vd_object_mid");                 // load the `)#` handle separator
    emitter.instruction("mov edx, 2");                                          // len(")#") = 2
    emitter.instruction("call __rt_vd_write");                                  // write `)#`

    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the object pointer
    emitter.instruction("call __rt_object_handle_of");                          // rax = this object's PHP handle (same value spl_object_id returns)
    emitter.instruction("call __rt_itoa");                                      // rax=digits ptr, rdx=digits len
    emitter.instruction("mov rsi, rax");                                        // digits ptr → write buffer
    emitter.instruction("call __rt_vd_write");                                  // write the object handle digits

    abi::emit_symbol_address(emitter, "rsi", "_vd_object_count_open");          // load the ` (` property-count opener
    emitter.instruction("mov edx, 2");                                          // len(" (") = 2
    emitter.instruction("call __rt_vd_write");                                  // write ` (`

    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the entry count
    emitter.instruction("call __rt_itoa");                                      // rax=digits ptr, rdx=digits len
    emitter.instruction("mov rsi, rax");                                        // digits ptr → write buffer
    emitter.instruction("call __rt_vd_write");                                  // write the property count digits

    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the object pointer
    emitter.instruction("call __rt_vd_open_brace");                             // `) {\n`, or debug_zval_dump()'s ` refcount(N){`

    emitter.instruction("add rsp, 16");                                         // release the object-header frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_var_dump_emit_object_key`: emit `<indent>[KEY]=>\n` for a property.
///
/// `KEY` arrives pre-rendered from the class descriptor and already carries its
/// quotes and any visibility annotation, so this reuses the bare `[` / `]=>\n`
/// delimiters rather than the hash walker's quoting pair.
/// Input: AArch64 x1=key ptr, x2=key len / x86_64 rdi=key ptr, rsi=key len.
pub fn emit_var_dump_emit_object_key(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_var_dump_emit_object_key_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: var_dump_emit_object_key ---");
    emitter.label_global("__rt_var_dump_emit_object_key");

    emitter.instruction("sub sp, sp, #32");                                     // allocate the key-line frame
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the key-line frame pointer
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save key ptr/len across the writes

    emitter.instruction("bl __rt_vd_pad");                                      // indent the key line
    abi::emit_symbol_address(emitter, "x1", "_vd_indent_open");                 // load the `[` opener
    emitter.instruction("mov x2, #1");                                          // len("[") = 1
    emitter.instruction("bl __rt_vd_write");                                    // write `[`
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload the rendered key pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the rendered key length
    emitter.instruction("bl __rt_vd_write");                                    // write the pre-rendered key text
    abi::emit_symbol_address(emitter, "x1", "_vd_close_arrow");                 // load the `]=>\n` closer
    emitter.instruction("mov x2, #4");                                          // len("]=>\n") = 4
    emitter.instruction("bl __rt_vd_write");                                    // write `]=>\n`

    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the key-line frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the Linux x86_64 object property-key line helper.
fn emit_var_dump_emit_object_key_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: var_dump_emit_object_key ---");
    emitter.label_global("__rt_var_dump_emit_object_key");

    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the key-line frame pointer
    emitter.instruction("sub rsp, 16");                                         // allocate the key-line frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the rendered key pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the rendered key length

    emitter.instruction("call __rt_vd_pad");                                    // indent the key line
    abi::emit_symbol_address(emitter, "rsi", "_vd_indent_open");                // load the `[` opener
    emitter.instruction("mov edx, 1");                                          // len("[") = 1
    emitter.instruction("call __rt_vd_write");                                  // write `[`
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // reload the rendered key pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload the rendered key length
    emitter.instruction("call __rt_vd_write");                                  // write the pre-rendered key text
    abi::emit_symbol_address(emitter, "rsi", "_vd_close_arrow");                // load the `]=>\n` closer
    emitter.instruction("mov edx, 4");                                          // len("]=>\n") = 4
    emitter.instruction("call __rt_vd_write");                                  // write `]=>\n`

    emitter.instruction("add rsp, 16");                                         // release the key-line frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_var_dump_emit_uninit_line`: emit `<indent>uninitialized(TYPE)\n`.
///
/// PHP renders a typed property read before its first write this way instead of
/// a value line, and omits it from the object's property count.
/// Input: AArch64 x1=type ptr, x2=type len / x86_64 rdi=type ptr, rsi=type len.
pub fn emit_var_dump_emit_uninit_line(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_var_dump_emit_uninit_line_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: var_dump_emit_uninit_line ---");
    emitter.label_global("__rt_var_dump_emit_uninit_line");

    emitter.instruction("sub sp, sp, #32");                                     // allocate the uninitialized-line frame
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the uninitialized-line frame pointer
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save type ptr/len across the writes

    emitter.instruction("bl __rt_vd_pad");                                      // indent the value line
    abi::emit_symbol_address(emitter, "x1", "_vd_uninit_prefix");               // load the `uninitialized(` prefix
    emitter.instruction("mov x2, #14");                                         // len("uninitialized(") = 14
    emitter.instruction("bl __rt_vd_write");                                    // write `uninitialized(`
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload the declared type-name pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the declared type-name length
    emitter.instruction("bl __rt_vd_write");                                    // write the declared type name
    abi::emit_symbol_address(emitter, "x1", "_vd_close_paren");                 // load the `)\n` closer
    emitter.instruction("mov x2, #2");                                          // len(")\n") = 2
    emitter.instruction("bl __rt_vd_write");                                    // write `)\n`

    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the uninitialized-line frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the Linux x86_64 uninitialized-property line helper.
fn emit_var_dump_emit_uninit_line_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: var_dump_emit_uninit_line ---");
    emitter.label_global("__rt_var_dump_emit_uninit_line");

    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the uninitialized-line frame pointer
    emitter.instruction("sub rsp, 16");                                         // allocate the uninitialized-line frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the declared type-name pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the declared type-name length

    emitter.instruction("call __rt_vd_pad");                                    // indent the value line
    abi::emit_symbol_address(emitter, "rsi", "_vd_uninit_prefix");              // load the `uninitialized(` prefix
    emitter.instruction("mov edx, 14");                                         // len("uninitialized(") = 14
    emitter.instruction("call __rt_vd_write");                                  // write `uninitialized(`
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // reload the declared type-name pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload the declared type-name length
    emitter.instruction("call __rt_vd_write");                                  // write the declared type name
    abi::emit_symbol_address(emitter, "rsi", "_vd_close_paren");                // load the `)\n` closer
    emitter.instruction("mov edx, 2");                                          // len(")\n") = 2
    emitter.instruction("call __rt_vd_write");                                  // write `)\n`

    emitter.instruction("add rsp, 16");                                         // release the uninitialized-line frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_var_dump_emit_recursion_line`: emit `<indent>*RECURSION*\n`.
///
/// PHP prints this in place of the value whenever a container is already on the
/// walk stack. Takes no arguments.
pub fn emit_var_dump_emit_recursion_line(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emitter.blank();
        emitter.comment("--- runtime: var_dump_emit_recursion_line ---");
        emitter.label_global("__rt_var_dump_emit_recursion_line");
        emitter.instruction("push rbp");                                        // save caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the recursion-line frame pointer
        emitter.instruction("call __rt_vd_pad");                                // indent the recursion marker
        abi::emit_symbol_address(emitter, "rsi", "_vd_recursion_line");         // load the `*RECURSION*\n` marker
        emitter.instruction("mov edx, 12");                                     // len("*RECURSION*\n") = 12
        emitter.instruction("call __rt_vd_write");                              // write `*RECURSION*\n`
        emitter.instruction("pop rbp");                                         // restore caller frame pointer
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: var_dump_emit_recursion_line ---");
    emitter.label_global("__rt_var_dump_emit_recursion_line");
    emitter.instruction("sub sp, sp, #16");                                     // allocate the recursion-line frame
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the recursion-line frame pointer
    emitter.instruction("bl __rt_vd_pad");                                      // indent the recursion marker
    abi::emit_symbol_address(emitter, "x1", "_vd_recursion_line");              // load the `*RECURSION*\n` marker
    emitter.instruction("mov x2, #12");                                         // len("*RECURSION*\n") = 12
    emitter.instruction("bl __rt_vd_write");                                    // write `*RECURSION*\n`
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the recursion-line frame
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_var_dump_object`: walk an object's declared properties and emit one
/// `<indent>[KEY]=>\n<indent>VALUE` block each, then one `["name"]=>` block per
/// dynamic property in insertion order.
///
/// Every value is handed to `__rt_var_dump_value`, which unboxes Mixed cells and
/// recurses into nested arrays, hashes and objects — so an object graph nests to
/// arbitrary depth, bounded only by the `_vd_seen` recursion guard. Properties
/// still carrying the uninitialized marker in their slot's high word render
/// `uninitialized(TYPE)` instead.
///
/// This walker does NOT emit the surrounding `object(C) (n) {` / `}` frame; the
/// tag-6 branch of `__rt_var_dump_value` owns that, exactly as the array frame is
/// owned by the tag-4/5 branches.
///
/// Input: AArch64 x0 / x86_64 rdi = object pointer.
pub fn emit_var_dump_object(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_var_dump_object_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: var_dump_object ---");
    emitter.label_global("__rt_var_dump_object");

    // Frame (80 bytes): [0] object ptr, [8] descriptor ptr, [16] property index,
    //   [24] property count, [32] descriptor row ptr, [40] property slot ptr,
    //   [64] saved x29, [72] saved x30.
    emitter.instruction("sub sp, sp, #80");                                     // allocate the object-walk frame
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the object-walk frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the object pointer
    emitter.instruction("str xzr, [sp, #48]");                                  // dynamic-properties-first flag not yet emitted
    emitter.instruction("ldr x9, [x0]");                                        // object header class id
    emitter.instruction("cmn x9, #2");                                          // class id -2 marks an incomplete object
    emitter.instruction("b.eq __rt_vd_obj_incomplete");                         // dump the projected name and properties

    // -- classes whose contract projects after the dynamic tail (GMP) dump it first --
    emitter.instruction("ldr x9, [x0]");                                        // load the runtime class id
    abi::emit_local_symbol_address(emitter, "x10", "_class_dump_dyn_first");    // resolve the dynamic-first flag table
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // read this class's ordering flag
    emitter.instruction("cbz x10, __rt_vd_obj_after_dyn_first");                // ordinary classes keep declared-then-dynamic order
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object for the dynamic hash lookup
    emitter.instruction("bl __rt_obj_dump_dyn_props");                          // x0 = dynamic-property hash, or 0
    emitter.instruction("cbz x0, __rt_vd_obj_mark_dyn_first");                  // no dynamic properties: just mark the order
    emitter.instruction("bl __rt_var_dump_hash");                               // emit the dynamic tail before the projection rows
    emitter.label("__rt_vd_obj_mark_dyn_first");
    emitter.instruction("mov x9, #1");                                          // record that the dynamic tail is already emitted
    emitter.instruction("str x9, [sp, #48]");                                   // save the ordering state for the done path
    emitter.label("__rt_vd_obj_after_dyn_first");

    emitter.instruction("ldr x0, [sp, #0]");                                    // restore the object pointer after the dynamic walk
    // A stdClass's properties are the entries of its hash at obj+8; they render exactly as a
    // hash body does (`["name"]=>` then the value). They used to be skipped: the declared-slot
    // walk below finds none, and every stdClass dumped as `object(stdClass)#n (0) {}`.
    // x11, not x9: the symbol load below materializes its address in x9.
    emitter.instruction("ldr x11, [x0]");                                       // load the runtime class id from the object header
    abi::emit_load_symbol_to_reg(emitter, "x10", "_stdclass_class_id", 0);      // load the compile-time stdClass class id
    emitter.instruction("cmp x11, x10");                                        // is this a stdClass instance?
    emitter.instruction("b.ne __rt_vd_obj_declared");                           // declared classes walk their descriptor
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the dynamic-property hash
    // Straight to the exit: the hash rendered here IS the dynamic-property hash the shared
    // append after the declared walk would render a second time.
    emit_branch_if_null_container(emitter, "x0", "x10", "__rt_vd_obj_exit");
    emitter.instruction("bl __rt_var_dump_hash");                               // render every dynamic property
    emitter.instruction("b __rt_vd_obj_exit");                                  // nothing is declared, and the hash is already shown
    emitter.label("__rt_vd_obj_declared");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object pointer
    emitter.instruction("bl __rt_vd_obj_desc");                                 // x0 = this class's var_dump descriptor
    emitter.instruction("str x0, [sp, #8]");                                    // save the descriptor pointer
    emitter.instruction("ldr x9, [x0]");                                        // load the declared property count
    emitter.instruction("str x9, [sp, #24]");                                   // save the property count for the loop guard
    emitter.instruction("str xzr, [sp, #16]");                                  // property index = 0

    emitter.label("__rt_vd_obj_loop");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the property index
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the property count
    emitter.instruction("cmp x9, x10");                                         // rendered every declared property?
    emitter.instruction("b.ge __rt_vd_obj_done");                               // walk complete

    // -- resolve this property's 48-byte descriptor row --
    emitter.instruction("ldr x11, [sp, #8]");                                   // reload the descriptor pointer
    emitter.instruction(&format!("mov x12, #{}", VD_DESC_ROW_BYTES));           // each descriptor row occupies 48 bytes
    emitter.instruction("mul x12, x9, x12");                                    // byte offset of this property's row
    emitter.instruction("add x11, x11, x12");                                   // advance into the descriptor
    emitter.instruction("add x11, x11, #8");                                    // skip the leading property-count word
    emitter.instruction("str x11, [sp, #32]");                                  // save the row pointer across the calls

    // -- resolve this property's 16-byte slot inside the instance --
    emitter.instruction("ldr x13, [x11, #16]");                                 // load the property's byte offset within the object
    emitter.instruction("ldr x14, [sp, #0]");                                   // reload the object pointer
    emitter.instruction("add x13, x14, x13");                                   // resolve the absolute property slot address
    emitter.instruction("str x13, [sp, #40]");                                  // save the slot pointer across the calls

    // -- emit `<indent>[KEY]=>\n` --
    emitter.instruction("ldr x1, [x11]");                                       // load the pre-rendered key pointer
    emitter.instruction("ldr x2, [x11, #8]");                                   // load the pre-rendered key length
    emitter.instruction("bl __rt_var_dump_emit_object_key");                    // emit `<indent>[KEY]=>\n`

    // -- an uninitialized typed property renders `uninitialized(TYPE)` --
    emitter.instruction("ldr x13, [sp, #40]");                                  // reload the property slot pointer
    emitter.instruction("ldr x11, [sp, #32]");                                  // recover the physical property's descriptor
    emitter.instruction("ldr x0, [x11, #24]");                                  // load the logical tag and native storage flags
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "x13", "x0", "x14", "__rt_vd_obj_marker");
    emit_uninit_sentinel_aarch64(emitter, "x15");                               // materialize the uninitialized-property marker
    emitter.instruction("cmp x14, x15");                                        // is this property still uninitialized?
    emitter.instruction("b.ne __rt_vd_obj_value");                              // initialized properties render their value

    emitter.instruction("ldr x11, [sp, #32]");                                  // reload the descriptor row pointer
    emitter.instruction("ldr x1, [x11, #32]");                                  // load the declared type-name pointer
    emitter.instruction("ldr x2, [x11, #40]");                                  // load the declared type-name length
    emitter.instruction("bl __rt_var_dump_emit_uninit_line");                   // emit `<indent>uninitialized(TYPE)\n`
    emitter.instruction("b __rt_vd_obj_next");                                  // continue with the next property

    emitter.label("__rt_vd_obj_value");
    // -- render the value line; __rt_var_dump_value unboxes Mixed cells (tag 7)
    //    and recurses into nested arrays/hashes/objects (tags 4/5/6) on its own --
    emitter.instruction("ldr x11, [sp, #32]");                                  // reload the descriptor row pointer
    emitter.instruction("ldr x13, [sp, #40]");                                  // reload the property slot pointer
    emitter.instruction("ldr x0, [x11, #24]");                                  // property value tag → value renderer
    emitter.instruction(&format!("tst x0, #{}", crate::codegen_support::sentinels::SERPROP_REFERENCE_PROPERTY_FLAG)); // does the descriptor mark a reference cell?
    emitter.instruction("b.eq __rt_vd_obj_no_ref_pending");                     // ordinary cells request no reference prefix
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_vd_zval");
    emitter.instruction("ldr x9, [x9]");                                        // load the debug_zval_dump() mode word
    emitter.instruction("cbnz x9, __rt_vd_obj_zval_ref");                       // debug_zval_dump() wraps the value instead
    emit_flag_shared_reference_property_aarch64(emitter);
    emitter.instruction("b __rt_vd_obj_no_ref_pending");                        // the slot resolves below
    emitter.label("__rt_vd_obj_zval_ref");
    emitter.instruction("ldr x0, [x13]");                                       // the slot holds a reference cell, or a borrowed constructor address
    emitter.instruction("bl __rt_vd_owner_count");                              // x0 = the cell's owner count, 0 for borrowed storage
    emitter.instruction(&format!("mov x9, #{BORROWED_REFERENCE_COUNT}"));       // borrowed storage: the property and the variable it aliases
    emitter.instruction("cmp x0, #0");                                          // does the slot point at an exact live cell?
    emitter.instruction("csel x9, x9, x0, eq");                                 // keep the cell's own count when it has one
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_vd_zref");
    emitter.instruction("str x9, [x10]");                                       // request `reference refcount(N) {` around the value
    emitter.instruction("ldr x11, [sp, #32]");                                  // reload the descriptor row pointer
    emitter.instruction("ldr x13, [sp, #40]");                                  // reload the property slot pointer
    emitter.instruction("ldr x0, [x11, #24]");                                  // reload the property value tag
    emitter.label("__rt_vd_obj_no_ref_pending");
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "x13", "x0", "x14", "__rt_vd_obj_payload");
    emitter.instruction("ldr x1, [x13]");                                       // slot low word → value renderer
    emitter.instruction("ldr x2, [x13, #8]");                                   // slot high word → value renderer
    emit_deref_reference_property_slot(emitter, "x0", "x1", "x2", "x9");
    emit_resolve_tagged_scalar_property_tag(emitter, "x0", "x2");
    emitter.instruction("bl __rt_var_dump_value");                              // emit `<indent>TYPE(VAL)\n` (recursing when needed)

    emitter.label("__rt_vd_obj_next");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the property index
    emitter.instruction("add x9, x9, #1");                                      // advance to the next declared property
    emitter.instruction("str x9, [sp, #16]");                                   // save the updated index
    emitter.instruction("b __rt_vd_obj_loop");                                  // continue the walk

    emitter.label("__rt_vd_obj_done");
    emitter.instruction("ldr x9, [sp, #48]");                                   // was the dynamic tail emitted first?
    emitter.instruction("cbnz x9, __rt_vd_obj_exit");                           // do not emit it a second time
    // -- dynamic properties follow the declared ones, in insertion order --
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object pointer
    emitter.instruction("bl __rt_obj_dump_dyn_props");                          // x0 = dynamic-property hash, or 0
    emitter.instruction("cbz x0, __rt_vd_obj_exit");                            // no dynamic properties to append
    emitter.instruction("bl __rt_var_dump_hash");                               // emit one `["name"]=>` block per dynamic property
    emitter.instruction("b __rt_vd_obj_exit");                                  // skip the incomplete-object projection

    emitter.label("__rt_vd_obj_incomplete");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object pointer
    emitter.instruction("mov x1, #0");                                          // get_object_vars-style visibility mode
    emitter.instruction("mov x2, #-1");                                         // global lexical scope
    emitter.instruction("bl __rt_object_to_hash");                              // project the synthetic name and opaque properties
    emitter.instruction("str x0, [sp, #48]");                                   // preserve the projected hash for release
    emitter.instruction("bl __rt_var_dump_hash");                               // dump the projected rows
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload the projected hash
    emitter.instruction("bl __rt_hash_free_deep");                              // release the throwaway projection
    emitter.instruction("b __rt_vd_obj_exit");                                  // finish the object body

    emitter.label("__rt_vd_obj_exit");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the object-walk frame
    emitter.instruction("ret");                                                 // return to the var_dump caller
}

/// Emits the Linux x86_64 object property walker.
fn emit_var_dump_object_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: var_dump_object ---");
    emitter.label_global("__rt_var_dump_object");

    // rbp-relative frame: [-8] object ptr, [-16] descriptor ptr, [-24] index,
    //   [-32] property count, [-40] descriptor row ptr, [-48] property slot ptr.
    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the object-walk frame pointer
    emitter.instruction("sub rsp, 64");                                         // allocate the object-walk frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the object pointer
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // dynamic-properties-first flag not yet emitted
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // object header class id
    emitter.instruction("cmp r9, -2");                                          // class id -2 marks an incomplete object
    emitter.instruction("je __rt_vd_obj_incomplete_x86");                       // dump the projected name and properties

    // -- classes whose contract projects after the dynamic tail (GMP) dump it first --
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // load the runtime class id
    abi::emit_local_symbol_address(emitter, "r10", "_class_dump_dyn_first");    // resolve the dynamic-first flag table
    emitter.instruction("cmp QWORD PTR [r10 + r9 * 8], 0");                     // does this class dump dynamic properties first?
    emitter.instruction("je __rt_vd_obj_after_dyn_first_x86");                  // ordinary classes keep declared-then-dynamic order
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the object for the dynamic hash lookup
    emitter.instruction("call __rt_obj_dump_dyn_props");                        // rax = dynamic-property hash, or 0
    emitter.instruction("test rax, rax");                                       // are there dynamic properties to emit?
    emitter.instruction("jz __rt_vd_obj_mark_dyn_first_x86");                   // no: just mark the order
    emitter.instruction("mov rdi, rax");                                        // dynamic-property hash -> hash walker
    emitter.instruction("call __rt_var_dump_hash");                             // emit the dynamic tail before the projection rows
    emitter.label("__rt_vd_obj_mark_dyn_first_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], 1");                         // record that the dynamic tail is already emitted
    emitter.label("__rt_vd_obj_after_dyn_first_x86");

    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // restore the object pointer after the dynamic walk
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // load the runtime class id from the object header
    abi::emit_load_symbol_to_reg(emitter, "r10", "_stdclass_class_id", 0);      // load the compile-time stdClass class id
    emitter.instruction("cmp r9, r10");                                         // is this a stdClass instance?
    emitter.instruction("jne __rt_vd_obj_declared_x86");                        // declared classes walk their descriptor
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // load the dynamic-property hash
    // Straight to the exit, as on AArch64: the dynamic append would render this hash again.
    emit_branch_if_null_container(emitter, "rdi", "r10", "__rt_vd_obj_exit_x86");
    emitter.instruction("call __rt_var_dump_hash");                             // render every dynamic property
    emitter.instruction("jmp __rt_vd_obj_exit_x86");                            // nothing is declared, and the hash is already shown
    emitter.label("__rt_vd_obj_declared_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the object pointer
    emitter.instruction("call __rt_vd_obj_desc");                               // rax = this class's var_dump descriptor
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the descriptor pointer
    emitter.instruction("mov r9, QWORD PTR [rax]");                             // load the declared property count
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // save the property count for the loop guard
    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // property index = 0

    emitter.label("__rt_vd_obj_loop_x86");
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // reload the property index
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the property count
    emitter.instruction("cmp r9, r10");                                         // rendered every declared property?
    emitter.instruction("jge __rt_vd_obj_done_x86");                            // walk complete

    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the descriptor pointer
    emitter.instruction(&format!("imul r9, r9, {}", VD_DESC_ROW_BYTES));        // each descriptor row occupies 48 bytes
    emitter.instruction("add r11, r9");                                         // advance into the descriptor
    emitter.instruction("add r11, 8");                                          // skip the leading property-count word
    emitter.instruction("mov QWORD PTR [rbp - 40], r11");                       // save the row pointer across the calls

    emitter.instruction("mov r10, QWORD PTR [r11 + 16]");                       // load the property's byte offset within the object
    emitter.instruction("add r10, QWORD PTR [rbp - 8]");                        // resolve the absolute property slot address
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save the slot pointer across the calls

    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // load the pre-rendered key pointer
    emitter.instruction("mov rsi, QWORD PTR [r11 + 8]");                        // load the pre-rendered key length
    emitter.instruction("call __rt_var_dump_emit_object_key");                  // emit `<indent>[KEY]=>\n`

    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // reload the property slot pointer
    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // recover the physical property's descriptor
    emitter.instruction("mov rcx, QWORD PTR [r11 + 24]");                       // load the logical tag and native storage flags
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "r10", "rcx", "rax", "__rt_vd_obj_marker");
    emitter.instruction("mov r10, rax");                                        // compare the marker selected by physical storage
    emitter.instruction("movabs r11, 0x7ffffffffffffffd");                      // materialize the uninitialized-property marker
    emitter.instruction("cmp r10, r11");                                        // is this property still uninitialized?
    emitter.instruction("jne __rt_vd_obj_value_x86");                           // initialized properties render their value

    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // reload the descriptor row pointer
    emitter.instruction("mov rdi, QWORD PTR [r11 + 32]");                       // load the declared type-name pointer
    emitter.instruction("mov rsi, QWORD PTR [r11 + 40]");                       // load the declared type-name length
    emitter.instruction("call __rt_var_dump_emit_uninit_line");                 // emit `<indent>uninitialized(TYPE)\n`
    emitter.instruction("jmp __rt_vd_obj_next_x86");                            // continue with the next property

    emitter.label("__rt_vd_obj_value_x86");
    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // reload the descriptor row pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // reload the property slot pointer
    emitter.instruction("mov rdi, QWORD PTR [r11 + 24]");                       // property value tag → value renderer
    emitter.instruction(&format!("test rdi, {}", crate::codegen_support::sentinels::SERPROP_REFERENCE_PROPERTY_FLAG)); // does the descriptor mark a reference cell?
    emitter.instruction("jz __rt_vd_obj_no_ref_pending_x86");                   // ordinary cells request no reference prefix
    crate::codegen_support::abi::emit_symbol_address(emitter, "r9", "_vd_zval");
    emitter.instruction("cmp QWORD PTR [r9], 0");                               // is debug_zval_dump() rendering?
    emitter.instruction("jne __rt_vd_obj_zval_ref_x86");                        // debug_zval_dump() wraps the value instead
    emit_flag_shared_reference_property_x86_64(emitter);
    emitter.instruction("jmp __rt_vd_obj_no_ref_pending_x86");                  // the slot resolves below
    emitter.label("__rt_vd_obj_zval_ref_x86");
    emitter.instruction("mov rdi, QWORD PTR [r10]");                            // the slot holds a reference cell, or a borrowed constructor address
    emitter.instruction("call __rt_vd_owner_count");                            // rax = the cell's owner count, 0 for borrowed storage
    emitter.instruction(&format!("mov r9d, {BORROWED_REFERENCE_COUNT}"));       // borrowed storage: the property and the variable it aliases
    emitter.instruction("test rax, rax");                                       // does the slot point at an exact live cell?
    emitter.instruction("cmovz rax, r9");                                       // keep the cell's own count when it has one
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_vd_zref");
    emitter.instruction("mov QWORD PTR [r8], rax");                             // request `reference refcount(N) {` around the value
    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // reload the descriptor row pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // reload the property slot pointer
    emitter.instruction("mov rdi, QWORD PTR [r11 + 24]");                       // reload the property value tag
    emitter.label("__rt_vd_obj_no_ref_pending_x86");
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "r10", "rdi", "r8", "__rt_vd_obj_payload");
    emitter.instruction("mov rsi, QWORD PTR [r10]");                            // slot low word → value renderer
    emitter.instruction("mov rdx, QWORD PTR [r10 + 8]");                        // slot high word → value renderer
    emit_deref_reference_property_slot(emitter, "rdi", "rsi", "rdx", "r8");
    emit_resolve_tagged_scalar_property_tag(emitter, "rdi", "rdx");
    emitter.instruction("call __rt_var_dump_value");                            // emit `<indent>TYPE(VAL)\n` (recursing when needed)

    emitter.label("__rt_vd_obj_next_x86");
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // reload the property index
    emitter.instruction("add r9, 1");                                           // advance to the next declared property
    emitter.instruction("mov QWORD PTR [rbp - 24], r9");                        // save the updated index
    emitter.instruction("jmp __rt_vd_obj_loop_x86");                            // continue the walk

    emitter.label("__rt_vd_obj_done_x86");
    emitter.instruction("cmp QWORD PTR [rbp - 56], 0");                         // was the dynamic tail emitted first?
    emitter.instruction("jne __rt_vd_obj_exit_x86");                            // do not emit it a second time
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the object pointer
    emitter.instruction("call __rt_obj_dump_dyn_props");                        // rax = dynamic-property hash, or 0
    emitter.instruction("test rax, rax");                                       // does the object carry dynamic properties?
    emitter.instruction("jz __rt_vd_obj_exit_x86");                             // no dynamic properties to append
    emitter.instruction("mov rdi, rax");                                        // dynamic-property hash → hash walker
    emitter.instruction("call __rt_var_dump_hash");                             // emit one `["name"]=>` block per dynamic property
    emitter.instruction("jmp __rt_vd_obj_exit_x86");                            // skip the incomplete-object projection

    emitter.label("__rt_vd_obj_incomplete_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // object pointer for the x86_64 projection ABI
    emitter.instruction("xor edx, edx");                                        // get_object_vars-style visibility mode
    emitter.instruction("mov rcx, -1");                                         // global lexical scope
    emitter.instruction("call __rt_object_to_hash");                            // project the synthetic name and opaque properties
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // preserve the projected hash for release
    emitter.instruction("mov rdi, rax");                                        // pass the projected hash to the walker
    emitter.instruction("call __rt_var_dump_hash");                             // dump the projected rows
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the projected hash into the free ABI
    emitter.instruction("call __rt_hash_free_deep");                            // release the throwaway projection
    emitter.instruction("jmp __rt_vd_obj_exit_x86");                            // finish the object body

    emitter.label("__rt_vd_obj_exit_x86");
    emitter.instruction("add rsp, 64");                                         // release the object-walk frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return to the var_dump caller
}
