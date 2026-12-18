//! Purpose:
//! Makes the cycle collector's reachability marking iterative. A node reached while a marking
//! pass is already running is pushed onto an off-heap worklist instead of being traversed by a
//! nested call, and the outermost `__rt_gc_mark_reachable` call visits the worklist in a loop.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//! - `crate::codegen_support::runtime::arrays::gc_mark_reachable`, between setting a node's
//!   reachable bit and its child visitor.
//!
//! Key details:
//! - Marking used to recurse once per edge of the longest path, about 130 bytes of native stack
//!   per node, so a linked list of 100k objects overflowed an 8 MiB stack when a collection ran.
//! - A node is pushed only after its reachable bit is set, so it enters the worklist at most
//!   once and the worklist never holds more entries than the snapshot has nodes.
//! - The worklist is libc storage, like the collector's other vectors: it never owns a PHP
//!   value, and growing it leaves the PHP heap untouched.
//! - The worklist lives for one collection only: `__rt_gc_finish_candidates` calls
//!   `__rt_gc_mark_stack_release`, which frees it and zeroes pointer, capacity and count. A hosted
//!   PHP extension discards its native state image at request or module shutdown, so a block
//!   still referenced from that image would leak.
//! - Only ordinary marking takes this path. The discovery, anchoring, and proof modes divert
//!   before a node is marked and keep their existing one-hop behaviour.

use super::gc_candidates::{load, op, restore, save};
use crate::{abi, Emitter, Arch};

/// Non-zero while an outermost marking call is visiting the worklist.
pub const ACTIVE_SYMBOL: &str = "_gc_mark_active";

/// Number of nodes currently waiting on the worklist.
pub const COUNT_SYMBOL: &str = "_gc_mark_stack_count";

/// Base address of the libc-allocated worklist.
const STACK_SYMBOL: &str = "_gc_mark_stack";

/// Pointer-slot capacity of the worklist.
const CAPACITY_SYMBOL: &str = "_gc_mark_stack_capacity";

/// Emits the hand-off between marking a node and visiting its children.
///
/// Expects the freshly marked node in the native unary register (`x0` / `rax`) and must be
/// followed immediately by the `__rt_gc_visit_children` label. A nested call pushes the node
/// and returns; the outermost call visits it, then every node pushed meanwhile, and returns
/// only when the worklist is empty — so callers still see a complete transitive marking.
pub fn emit_visit_or_enqueue(emitter: &mut impl Emitter) {
    load(emitter, "x17", "r8", ACTIVE_SYMBOL);
    op(emitter, "cbz x17, __rt_gc_mark_drive", "test r8, r8", "is an outer marking call already visiting the worklist?");
    if emitter.arch() == Arch::X86_64 {
        op(emitter, "", "jz __rt_gc_mark_drive", "the outermost call drives the worklist itself");
    }
    abi::emit_jump(emitter, "__rt_gc_mark_push");

    emitter.label("__rt_gc_mark_drive");
    abi::emit_frame_prologue(emitter, 16);
    op(emitter, "mov x17, #1", "mov r8, 1", "nested marking calls must enqueue from here on");
    abi::emit_store_reg_to_symbol(emitter, if emitter.arch() == Arch::AArch64 { "x17" } else { "r8" }, ACTIVE_SYMBOL, 0);
    abi::emit_call_label(emitter, "__rt_gc_visit_children");
    emitter.label("__rt_gc_mark_drive_loop");
    abi::emit_call_label(emitter, "__rt_gc_mark_pop");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_gc_mark_drive_done");
    abi::emit_call_label(emitter, "__rt_gc_visit_children");
    abi::emit_jump(emitter, "__rt_gc_mark_drive_loop");
    emitter.label("__rt_gc_mark_drive_done");
    abi::emit_store_zero_to_symbol(emitter, ACTIVE_SYMBOL, 0);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Emits `__rt_gc_mark_push`, `__rt_gc_mark_pop` and `__rt_gc_mark_stack_release`.
pub fn emit_gc_mark_stack(emitter: &mut impl Emitter) {
    emit_push(emitter);
    emit_pop(emitter);
    emit_release(emitter);
}

/// Emits `__rt_gc_mark_stack_release`: frees the libc worklist and zeroes pointer, capacity and
/// count, so the next collection that needs one allocates afresh.
///
/// The collector calls it once per collection, after marking has drained the worklist. The
/// buffer must not outlive a collection: a hosted extension keeps its native globals in a state
/// image that is snapshotted and zeroed around every call, and that image is discarded at
/// request or module shutdown, so a pointer left in it would leak the block. A null pointer
/// (no nested marking happened) costs one load and a compare.
fn emit_release(e: &mut impl Emitter) {
    e.blank();
    e.comment("--- runtime: gc_mark_stack_release ---");
    e.label_global("__rt_gc_mark_stack_release");
    abi::emit_frame_prologue(e, 16);
    load(e, "x0", "rdi", STACK_SYMBOL);
    op(e, "cbz x0, __rt_gc_mark_stack_release_done", "test rdi, rdi", "skip the release when no worklist was ever allocated");
    if e.arch() == Arch::X86_64 {
        op(e, "", "jz __rt_gc_mark_stack_release_done", "an unallocated worklist owns nothing");
    }
    e.bl_c("free"); // return the drained worklist to libc
    abi::emit_store_zero_to_symbol(e, STACK_SYMBOL, 0);
    abi::emit_store_zero_to_symbol(e, CAPACITY_SYMBOL, 0);
    abi::emit_store_zero_to_symbol(e, COUNT_SYMBOL, 0);
    e.label("__rt_gc_mark_stack_release_done");
    abi::emit_frame_restore(e, 16);
    abi::emit_return(e);
}

/// Emits `__rt_gc_mark_push`: appends the marked node in `x0` / `rax` to the worklist.
///
/// Grows the worklist geometrically through the collector's register-preserving `realloc`
/// wrapper; an allocation failure ends in the ordinary out-of-memory fatal.
fn emit_push(e: &mut impl Emitter) {
    e.blank();
    e.comment("--- runtime: gc_mark_push ---");
    e.label_global("__rt_gc_mark_push");
    abi::emit_frame_prologue(e, 32);
    save(e, 0);
    // -- grow the raw worklist only when its current capacity is exhausted --
    load(e, "x9", "r10", COUNT_SYMBOL);
    load(e, "x10", "r11", CAPACITY_SYMBOL);
    op(e, "cmp x9, x10", "cmp r10, r11", "check whether the worklist has an unused slot");
    op(e, "b.lo __rt_gc_mark_push_ready", "jb __rt_gc_mark_push_ready", "reuse the existing raw buffer when capacity suffices");
    op(e, "lsl x10, x10, #1", "shl r11, 1", "grow capacity geometrically to amortize pushes");
    op(e, "cmp x10, #256", "cmp r11, 256", "ensure the first allocation has a useful minimum capacity");
    op(e, "b.hs __rt_gc_mark_push_capacity", "jae __rt_gc_mark_push_capacity", "keep an already sufficient doubled capacity");
    op(e, "mov x10, #256", "mov r11, 256", "initialize capacity for an empty worklist");
    e.label("__rt_gc_mark_push_capacity");
    abi::emit_store_reg_to_symbol(e, if e.arch() == Arch::AArch64 { "x10" } else { "r11" }, CAPACITY_SYMBOL, 0);
    op(e, "lsl x1, x10, #3", "lea rsi, [r11 * 8]", "convert the pointer-slot capacity into a libc allocation size");
    load(e, "x0", "rdi", STACK_SYMBOL);
    abi::emit_call_label(e, "__rt_gc_candidate_realloc");
    abi::emit_branch_if_int_result_nonzero(e, "__rt_gc_mark_push_allocated");
    abi::emit_jump(e, "__rt_heap_allocation_failed");
    e.label("__rt_gc_mark_push_allocated");
    abi::emit_store_reg_to_symbol(e, abi::int_result_reg(e), STACK_SYMBOL, 0);
    // -- append the node without creating a PHP owner --
    e.label("__rt_gc_mark_push_ready");
    restore(e, 0);
    load(e, "x9", "r10", STACK_SYMBOL);
    load(e, "x10", "r11", COUNT_SYMBOL);
    op(e, "str x0, [x9, x10, lsl #3]", "mov QWORD PTR [r10 + r11 * 8], rax", "queue the marked node for the outermost marking call");
    op(e, "add x10, x10, #1", "add r11, 1", "advance the published worklist length");
    abi::emit_store_reg_to_symbol(e, if e.arch() == Arch::AArch64 { "x10" } else { "r11" }, COUNT_SYMBOL, 0);
    abi::emit_frame_restore(e, 32);
    abi::emit_return(e);
}

/// Emits `__rt_gc_mark_pop`: returns the most recently queued node, or zero when none is left.
///
/// Leaf routine. Depth-first order keeps the worklist small on wide graphs.
fn emit_pop(e: &mut impl Emitter) {
    e.blank();
    e.comment("--- runtime: gc_mark_pop ---");
    e.label_global("__rt_gc_mark_pop");
    load(e, "x10", "r11", COUNT_SYMBOL);
    op(e, "cbz x10, __rt_gc_mark_pop_empty", "test r11, r11", "is any marked node still waiting for its child visit?");
    if e.arch() == Arch::X86_64 {
        op(e, "", "jz __rt_gc_mark_pop_empty", "an empty worklist ends the marking pass");
    }
    op(e, "sub x10, x10, #1", "sub r11, 1", "take the most recently queued node");
    abi::emit_store_reg_to_symbol(e, if e.arch() == Arch::AArch64 { "x10" } else { "r11" }, COUNT_SYMBOL, 0);
    load(e, "x9", "r10", STACK_SYMBOL);
    op(e, "ldr x0, [x9, x10, lsl #3]", "mov rax, QWORD PTR [r10 + r11 * 8]", "hand the node to the child visitor");
    abi::emit_return(e);
    e.label("__rt_gc_mark_pop_empty");
    op(e, "mov x0, #0", "xor eax, eax", "report that every reachable node has been visited");
    abi::emit_return(e);
}

/// Reserves the non-recursive marking worklist and its traversal state.
pub fn append_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    for symbol in [ACTIVE_SYMBOL, STACK_SYMBOL, COUNT_SYMBOL, CAPACITY_SYMBOL] {
        out.push_str(&target.common(symbol, 8));
    }
}
