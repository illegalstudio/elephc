//! Purpose:
//! Visits and releases object-owned cells stored by eval outside PHP property storage.
//!
//! Called from:
//! - Native GC object counting/marking and the final object deep-free path.
//!
//! Key details:
//! - Optional callbacks use the C ABI on every target and return borrowed child cells.
//! - Final release returns an owned exception box; native propagation happens after Rust returns.
//! - Counting includes these edges so retained closure receivers are not false GC roots.
//! - Marking happens after the parent mark; cycles cannot recurse indefinitely.

use crate::{abi, Emitter, Arch};

/// Traverses resources through the same borrowed child ABI as eval objects.
pub(crate) const RESOURCE_CHILDREN: &str = "__rt_gc_eval_resource_children";
/// Runtime-installed hook whose absence makes final eval child release a no-op.
const FINAL_RELEASE_CALLBACK: &str = "_elephc_eval_object_release_fn";

/// Skips an absent eval hook while retaining bounded cleanup for every installed callback.
/// The caller owns the pending exception slot and ignores the callback's caught flag.
pub fn emit_guarded_final_release(
    emitter: &mut impl Emitter, payload: &str, pending: usize, done: &str,
) {
    let scratch = if emitter.arch() == Arch::AArch64 { "x9" } else { "r10" };
    abi::emit_load_symbol_to_reg(emitter, scratch, FINAL_RELEASE_CALLBACK, 0);
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("cbz {scratch}, {done}"));                 // no installed hook owns external object children
    } else {
        emitter.instruction(&format!("test {scratch}, {scratch}"));             // test registration without reading object or callback storage
        emitter.instruction(&format!("jz {done}"));                             // avoid a protected boundary around an absent callback
    }
    crate::cleanup::invoke::emit_guarded_cleanup_call(
        emitter, "__rt_eval_object_release_children", payload, pending,
    );
    emitter.label(done);
}

/// Emits optional eval object-edge traversal and final-release C-ABI helpers.
pub fn emit_gc_eval_object_children(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: gc_eval_object_children_count_all ---");
    emitter.label_global("__rt_gc_eval_object_children_count_all");
    // -- the sibling counts every borrowed edge without changing the old count/mark ABI --
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x2, #2");                                  // select all-edge counting while preserving the object
        }
        Arch::X86_64 => {
            emitter.instruction("mov edx, 2");                                  // select all-edge counting while preserving the object
        }
    }
    abi::emit_jump(emitter, "__rt_gc_eval_object_children");
    match emitter.arch() {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
    emit_resource_children(emitter);
    emit_final_release(emitter);
}

/// Delimits the weak resource lookup and forwards the collector's existing mode arguments.
fn emit_resource_children(emitter: &mut impl Emitter) {
    let owner = emitter.int_arg_reg_name(0);
    let kind = emitter.secondary_scratch_reg();
    let leaf = "__rt_gc_eval_resource_children_leaf";
    let tag = crate::owner_layout::GC_RESOURCE_CELL_TAG;
    emitter.label_global(RESOURCE_CHILDREN);
    crate::layout::emit_load_mixed_low(emitter, kind, owner);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("tbnz {kind}, #63, {leaf}"));          // closed resource cells carry a negative inventory id
            emitter.instruction(&format!("tbz {kind}, #62, {leaf}"));           // native resource payloads have no eval registration
            emitter.instruction(&format!("orr {owner}, {owner}, #{tag:#x}"));   // encode a resource cell for the shared visitor
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("shr {kind}, 62"));                    // isolate the sign and eval namespace bits
            emitter.instruction(&format!("cmp {kind}, 1"));                     // require a positive payload in the eval namespace
            emitter.instruction(&format!("jne {leaf}"));                        // closed and native resources have no eval children
            emitter.instruction(&format!("bts {owner}, {}", tag.trailing_zeros())); // encode a resource cell for the shared visitor
        }
    }
    abi::emit_jump(emitter, "__rt_gc_eval_object_children");
    emitter.label(leaf);
    emitter.emit_load_int_immediate(emitter.int_result_reg(), 0);
    emitter.emit_return();
}

/// Emits AAPCS64 traversal with x0 = object, x1 = unused candidate, x2 = mark flag.
fn emit_aarch64(emitter: &mut impl Emitter) {
    emitter.label_global("__rt_gc_eval_object_children");
    // -- preserve enumeration state across Rust callbacks and recursive marking --
    emitter.instruction("sub sp, sp, #64");                                     // reserve aligned state and saved frame registers
    emitter.instruction("stp x29, x30, [sp, #48]");                             // preserve the caller frame and return address
    emitter.instruction("add x29, sp, #48");                                    // establish a stable frame for nested calls
    emitter.instruction("str x0, [sp]");                                        // save the raw owning object identity
    emitter.instruction("str x2, [sp, #8]");                                    // preserve the count-versus-mark mode
    emitter.instruction("str xzr, [sp, #16]");                                  // enumerate from the first child
    emitter.label("__rt_gc_eval_object_children_loop");
    abi::emit_load_symbol_to_reg(emitter, "x10", "_elephc_eval_object_gc_child_fn", 0);
    emitter.instruction("cbz x10, __rt_gc_eval_object_children_done");          // programs without eval have no external object edges
    emitter.instruction("ldr x0, [sp]");                                        // pass the owner identity to the C callback
    emitter.instruction("ldr x1, [sp, #16]");                                   // pass the current child index
    emitter.instruction("blr x10");                                             // borrow one retained child without allocating or changing ownership
    emitter.instruction("cbz x0, __rt_gc_eval_object_children_done");           // zero terminates this object's child sequence
    emitter.instruction("ldr x9, [sp, #8]");                                    // select the requested collector phase
    emitter.instruction("cmp x9, #3");                                          // pure work accounting must not alter incoming counts or reachability
    emitter.instruction("b.eq __rt_gc_eval_object_children_next");              // the enumeration index already counts each borrowed child
    emitter.instruction("cmp x9, #2");                                          // the new sibling explicitly selects incoming-edge counting
    emitter.instruction("b.eq __rt_gc_eval_object_children_record_all");        // mode two records each retained child once
    emitter.instruction("cbnz x9, __rt_gc_eval_object_children_mark");          // recursively mark children only during reachability traversal
    emitter.label("__rt_gc_eval_object_children_record_all");
    emitter.instruction("bl __rt_gc_note_child_ref");                           // count the real incoming edge to this child cell
    emitter.instruction("b __rt_gc_eval_object_children_next");                 // continue enumeration after recording the edge
    emitter.label("__rt_gc_eval_object_children_mark");
    emitter.instruction("bl __rt_gc_mark_reachable");                           // mark the child cell and its transitive payload graph
    emitter.label("__rt_gc_eval_object_children_next");
    emitter.instruction("ldr x9, [sp, #16]");                                   // recover the index after callback or recursive clobbers
    emitter.instruction("add x9, x9, #1");                                      // advance to the next retained child
    emitter.instruction("str x9, [sp, #16]");                                   // persist the next enumeration index
    emitter.instruction("b __rt_gc_eval_object_children_loop");                 // continue until the callback reports no child
    emitter.label("__rt_gc_eval_object_children_done");
    emitter.instruction("ldr x9, [sp, #8]");                                    // distinguish pure child-count mode from ARM incoming-count updates
    emitter.instruction("cmp x9, #3");                                          // only scan-cost callers consume the enumerated slot count
    emitter.instruction("ldr x0, [sp, #16]");                                   // recover the number of native children actually enumerated
    emitter.instruction("csel x0, x0, xzr, eq");                                // preserve the established zero result for the other ARM GC modes
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore the caller frame and return address
    emitter.instruction("add sp, sp, #64");                                     // discard the traversal state
    emitter.instruction("ret");                                                 // resume the ordinary object-property walk

}

/// Emits System V traversal with rdi = object, rsi = candidate, rdx = mark flag.
fn emit_x86_64(emitter: &mut impl Emitter) {
    emitter.label_global("__rt_gc_eval_object_children");
    // -- preserve enumeration state across Rust callbacks and recursive marking --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame across nested calls
    emitter.instruction("sub rsp, 48");                                         // reserve six words while maintaining C-call stack alignment
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the raw owning object identity
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the candidate whose incoming edges are counted
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // preserve the count-versus-mark mode
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // enumerate from the first child
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // start with no matching incoming edges
    emitter.label("__rt_gc_eval_object_children_loop");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_eval_object_gc_child_fn", 0);
    emitter.instruction("test r10, r10");                                       // check whether eval installed the optional edge enumerator
    emitter.instruction("jz __rt_gc_eval_object_children_done");                // programs without eval have no external object edges
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the owner identity using the C ABI
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // pass the current child index
    emitter.instruction("call r10");                                            // borrow one retained child without changing ownership
    emitter.instruction("test rax, rax");                                       // check for the end of this object's child sequence
    emitter.instruction("jz __rt_gc_eval_object_children_done");                // zero terminates enumeration
    emitter.instruction("cmp QWORD PTR [rbp - 24], 3");                         // pure slot counting must not mark or update incoming metadata
    emitter.instruction("je __rt_gc_eval_object_children_cost_x");              // count the borrowed edge without touching its ownership
    emitter.instruction("cmp QWORD PTR [rbp - 24], 2");                         // distinguish all-edge priming from the old count/mark modes
    emitter.instruction("je __rt_gc_eval_object_children_count_all_x");         // record every retained child during cache priming
    emitter.instruction("cmp QWORD PTR [rbp - 24], 0");                         // select the requested collector phase
    emitter.instruction("jne __rt_gc_eval_object_children_mark");               // recursively mark children during reachability traversal
    emitter.instruction("cmp rax, QWORD PTR [rbp - 16]");                       // compare this child with the candidate being recounted
    emitter.instruction("jne __rt_gc_eval_object_children_next");               // other children do not contribute to this candidate
    emitter.instruction("add QWORD PTR [rbp - 40], 1");                         // count one actual owning edge to the candidate
    emitter.instruction("jmp __rt_gc_eval_object_children_next");               // continue enumeration after recording the edge
    emitter.label("__rt_gc_eval_object_children_cost_x");
    emitter.instruction("add QWORD PTR [rbp - 40], 1");                         // account for a native slot visited by the ordinary object scanner
    emitter.instruction("jmp __rt_gc_eval_object_children_next");               // keep count-only traversal separate from collector state updates
    emitter.label("__rt_gc_eval_object_children_count_all_x");
    emitter.instruction("call __rt_gc_note_child_ref");                         // cache the borrowed child's incoming edge without retaining it
    emitter.instruction("jmp __rt_gc_eval_object_children_next");               // continue after the register-preserving edge update
    emitter.label("__rt_gc_eval_object_children_mark");
    emitter.instruction("call __rt_gc_mark_reachable");                         // pass the child in the runtime's rax convention
    emitter.label("__rt_gc_eval_object_children_next");
    emitter.instruction("add QWORD PTR [rbp - 32], 1");                         // advance the index preserved across recursive calls
    emitter.instruction("jmp __rt_gc_eval_object_children_loop");               // continue until the callback reports no child
    emitter.label("__rt_gc_eval_object_children_done");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // return the candidate's incoming edge count
    emitter.instruction("mov rsp, rbp");                                        // discard enumeration locals
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // resume the ordinary object-property walk

}

/// Calls Rust's final-release hook and propagates its owned exception only after the callback returns.
fn emit_final_release(emitter: &mut impl Emitter) {
    emitter.label_global("__rt_eval_object_release_children");
    let result = abi::int_result_reg(emitter);
    let arg = abi::int_arg_reg_name(emitter, 0);
    let callback = abi::secondary_scratch_reg(emitter);
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, arg, 8);
    abi::emit_load_symbol_to_reg(emitter, result, FINAL_RELEASE_CALLBACK, 0);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_eval_object_release_children_done");
    emitter.instruction(&format!("mov {callback}, {result}"));                  // preserve the hook address while restoring its receiver argument
    abi::load_at_offset(emitter, arg, 8);
    abi::emit_call_reg(emitter, callback);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_eval_object_release_children_throw");
    emitter.label("__rt_eval_object_release_children_done");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
    emitter.label("__rt_eval_object_release_children_throw");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_jump(emitter, "__rt_throw_boxed_destructor_exception");
}
