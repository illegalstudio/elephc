//! Purpose:
//! Emits temporary word-vector allocation and retirement through libc.
//!
//! Called from:
//! - Merge sorting, float sorting native regex captures and user identity lookup.
//!
//! Key details:
//! - The vector's element count uses the caller's existing bounds.
//! - These buffers always use the matching libc deallocator.

use crate::{abi, callables::argument_storage, Arch, Emitter, ValueTag};

use crate::portable::{Asm, Cond};

const SORT_CLEANUP: &str = "__rt_merge_sort_unwind";

// Keep the charged size beside the guard, outside the two payload runs.
// The unwinder supplies the guard address even after leaving the sort frame.
const SORT_SIZE: usize = crate::activation_records::GUARD_BYTES;
const SORT_RECORD: usize = SORT_SIZE + 16;

/// Allocates both runs against the PHP budget before entering any comparator.
pub fn emit_guard_sort_runs(emitter: &mut impl Emitter, bytes: usize, slot: usize) {
    use crate::activation_records::GUARD_OWNER;
    let arg = emitter.int_arg_reg_name(0);
    let result = emitter.int_result_reg();
    let record = emitter.secondary_scratch_reg();
    emitter.load_at_offset(arg, bytes);
    emitter.instruction(match emitter.arch() {
        Arch::AArch64 => "lsl x0, x0, #1",
        Arch::X86_64 => "shl rdi, 1",
    });                                                                         // doubling the bounded 32-bit payload fits both target ABIs
    emitter.emit_reserve_temporary_stack(SORT_RECORD);
    emitter.emit_temporary_stack_address(record, 0);
    emitter.emit_store_to_address(arg, record, SORT_SIZE);
    emitter.bl_c(crate::bridge_memory::CHARGE_SYMBOL);
    emitter.emit_branch_if_int_result_zero("__rt_merge_sort_refused");
    emitter.emit_load_temporary_stack_slot(arg, SORT_SIZE);
    emitter.bl_c("malloc");
    emitter.emit_branch_if_int_result_nonzero("__rt_merge_sort_allocated");
    emitter.emit_load_temporary_stack_slot(arg, SORT_SIZE);
    emitter.bl_c(crate::bridge_memory::RELEASE_SYMBOL);
    emitter.label("__rt_merge_sort_refused");
    emitter.emit_load_temporary_stack_slot(result, SORT_SIZE);
    emitter.emit_release_temporary_stack(SORT_RECORD);
    emitter.emit_jump("__rt_heap_allocation_failed");
    emitter.label("__rt_merge_sort_allocated");
    emitter.store_at_offset(result, slot);
    crate::guarded_owners::emit_publish_at_stack(
        emitter, result, SORT_CLEANUP, record, crate::RecordOffset::new(0), crate::RecordOffset::new(GUARD_OWNER),
    );
}

/// Cancels exceptional cleanup before freeing both runs on successful copy-back.
pub fn emit_release_sort_runs(emitter: &mut impl Emitter, slot: usize) {
    crate::guarded_owners::emit_detach_at_stack(emitter, crate::RecordOffset::new(0));
    emit_release_frame_vector(emitter, slot);
    emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), SORT_SIZE);
    emitter.emit_release_temporary_stack(SORT_RECORD);
    emitter.bl_c(crate::bridge_memory::RELEASE_SYMBOL);
}

/// Keeps the charge live through free, including when a comparator unwinds.
pub fn emit_sort_run_cleanup(emitter: &mut impl Emitter) {
    emitter.label_global(SORT_CLEANUP);
    emitter.emit_frame_prologue(32);
    let record = emitter.secondary_scratch_reg();
    let arg = emitter.int_arg_reg_name(0);
    emitter.emit_reg_move(record, arg);
    emitter.emit_load_from_address(arg, record, SORT_SIZE);
    emitter.store_at_offset(arg, 8);
    crate::frame_owners::emit_take_addressed(
        emitter, record, crate::RecordOffset::new(crate::activation_records::GUARD_OWNER),
    );
    emitter.emit_reg_move(arg, emitter.int_result_reg());
    emitter.bl_c("free");
    emitter.load_at_offset(arg, 8);
    emitter.emit_frame_restore(32);
    emitter.emit_jump(&emitter.extern_symbol(crate::bridge_memory::RELEASE_SYMBOL));
}

/// Controls when a frame slot stops publishing its libc-owned pointer.
#[derive(Clone, Copy)]
pub enum RetireSlot {
    /// The caller leaves the original spill in a frame it is about to retire.
    Keep,
    /// Clear the pointer before releasing the owner on an unwind path.
    BeforeFree,
    /// Release first and then clear the pointer before reusing the frame.
    AfterFree,
}

/// Allocates a native word vector whose count is stored at a fixed local frame offset.
pub fn emit_allocate_frame_vector(
    emitter: &mut impl Emitter, count: usize, slot: usize, ready: &str,
) {
    let argument = emitter.int_arg_reg_name(0);
    let result = emitter.int_result_reg();
    emitter.load_at_offset(argument, count);
    emit_allocate_counted_words(emitter);
    emitter.store_at_offset(result, slot);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #0");                                  // detect allocation failure without changing the returned pointer
            emitter.instruction(&format!("b.ne {ready}"));                      // enter the ready path on successful allocation
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, 0");                                  // detect allocation failure without changing the returned pointer
            emitter.instruction(&format!("jne {ready}"));                       // enter the ready path on successful allocation
        }
    }
    emitter.emit_jump("__rt_heap_allocation_failed");
}

/// Allocates a byte buffer using the size in a frame slot. A null result is
/// stored for callers that must handle a failed lookup without raising an error.
pub fn emit_try_allocate_frame_bytes(emitter: &mut impl Emitter, size: usize, slot: usize) {
    emitter.load_at_offset(emitter.int_arg_reg_name(0), size);
    emitter.bl_c("malloc");
    emitter.store_at_offset(emitter.int_result_reg(), slot);
}

/// Frees the native buffer saved in a fixed local frame slot.
pub fn emit_release_frame_vector(emitter: &mut impl Emitter, slot: usize) {
    emitter.load_at_offset(emitter.int_arg_reg_name(0), slot);
    emitter.bl_c("free");
}

/// Allocates a native word vector whose count is staged relative to the current stack pointer.
pub fn emit_allocate_stack_vector(
    emitter: &mut impl Emitter, count: usize, slot: usize, failure: &str,
) {
    load_stack_argument(emitter, count);
    emit_allocate_counted_words(emitter);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz x0, {failure}"));                 // leave allocation failure in the caller's cleanup path
            emitter.instruction(&format!("str x0, [sp, #{slot}]"));             // publish only a successful vector
        }
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // inspect the new native allocation
            emitter.instruction(&format!("jz {failure}"));                      // leave allocation failure in the caller's cleanup path
            emitter.instruction(&format!("mov QWORD PTR [rsp + {slot}], rax")); // publish only a successful vector
        }
    }
}

/// Frees the libc-owned offset or row vector staged relative to the current stack pointer.
pub fn emit_release_stack_vector(emitter: &mut impl Emitter, slot: usize, retire: RetireSlot) {
    load_stack_argument(emitter, slot);
    if matches!(retire, RetireSlot::BeforeFree) {
        clear_stack_slot(emitter, slot);
    }
    emitter.bl_c("free");
    if matches!(retire, RetireSlot::AfterFree) {
        clear_stack_slot(emitter, slot);
    }
}

/// Releases a non-null staging pointer, leaving the null branch under caller control.
pub fn emit_release_stack_vector_or_jump(emitter: &mut impl Emitter, slot: usize, empty: &str) {
    load_stack_argument(emitter, slot);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz x0, {empty}"));                   // keep the caller's null-owner branch
        }
        Arch::X86_64 => {
            emitter.instruction("test rdi, rdi");                               // check the staged vector's pointer
            emitter.instruction(&format!("jz {empty}"));                        // keep the caller's null-owner branch
        }
    }
    emitter.bl_c("free");
}

/// Closes an opaque native handle before retiring its libc-owned companion vector.
pub fn emit_close_and_release_stack_vector(
    emitter: &mut impl Emitter,
    handle: usize,
    close: &str,
    vector: usize,
    empty: Option<&str>,
) {
    load_stack_argument(emitter, handle);
    clear_stack_slot(emitter, handle);
    emitter.bl_c(close);
    if let Some(empty) = empty {
        emit_release_stack_vector_or_jump(emitter, vector, empty);
    } else {
        emit_release_stack_vector(emitter, vector, RetireSlot::BeforeFree);
    }
}

/// Transfers an initialized native vector of packed array owners into a boxed outer array.
///
/// The caller supplies the element count, vector, result and cursor stack slots. Only
/// the pointer vector uses libc storage. Its elements are ordinary runtime array owners.
pub fn emit_pack_array_owners(
    emitter: &mut impl Emitter,
    count: usize,
    vector: usize,
    outer: usize,
    cursor: usize,
    prefix: &str,
) {
    let next = format!("{prefix}_loop");
    let free = format!("{prefix}_free");
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter, 0);
    let arg1 = abi::int_arg_reg_name(emitter, 1);
    let (stack, index, table, address) = match emitter.arch() {
        Arch::AArch64 => ("sp", "x9", "x10", "x11"),
        Arch::X86_64 => ("rsp", "r9", "r10", "r11"),
    };
    load_stack_argument(emitter, count);
    argument_storage::emit_allocate_mixed_array(emitter);
    emitter.emit_store_to_address(result, stack, outer);
    emitter.emit_store_zero_to_address(stack, cursor);
    emitter.label(&next);
    emitter.emit_load_from_address(index, stack, cursor);
    emitter.emit_load_from_address(table, stack, count);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmp x9, x10");                                 // compare the cursor with the initialized row count
            emitter.instruction(&format!("b.hs {free}"));                       // every row owner has transferred
            emitter.emit_load_from_address(table, stack, vector);
            emitter.instruction("add x11, x10, x9, lsl #3");                    // address the current owner slot
        }
        Arch::X86_64 => {
            emitter.instruction("cmp r9, r10");                                 // compare the cursor with the initialized row count
            emitter.instruction(&format!("jae {free}"));                        // every row owner has transferred
            emitter.emit_load_from_address(table, stack, vector);
            emitter.instruction("lea r11, [r10 + r9 * 8]");                     // address the current owner slot
        }
    }
    crate::frame_owners::emit_take_addressed(emitter, address, crate::RecordOffset::new(0));
    argument_storage::emit_box_owned_container(emitter, result, arg1, ValueTag::INDEXED_ARRAY, |emitter| {
        emitter.emit_call_label("__rt_decref_array");
    });
    emitter.emit_load_from_address(arg0, stack, outer);
    argument_storage::emit_append_owned_cell_from_registers(emitter, arg0, arg1, result);
    emitter.emit_store_to_address(result, stack, outer);
    emitter.emit_load_from_address(index, stack, cursor);
    emitter.instruction(match emitter.arch() {
        Arch::AArch64 => "add x9, x9, #1",
        Arch::X86_64 => "inc r9",
    });                                                                         // advance to the next published owner
    emitter.emit_store_to_address(index, stack, cursor);
    abi::emit_jump(emitter, &next);
    emitter.label(&free);
    emit_release_stack_vector(emitter, vector, RetireSlot::BeforeFree);
}

/// Scales the caller-validated count before calling libc.
fn emit_allocate_counted_words(emitter: &mut impl Emitter) {
    emitter.instruction(match emitter.arch() {
        Arch::AArch64 => "lsl x0, x0, #3",
        Arch::X86_64 => "shl rdi, 3",
    });                                                                         // reserve one native word per element
    emitter.bl_c("malloc");
}

/// Loads a stack-relative count or pointer into the first native C argument.
fn load_stack_argument(emitter: &mut impl Emitter, slot: usize) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x0, [sp, #{slot}]"));             // read the staged native argument
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {slot}]")); // read the staged native argument
        }
    }
}

/// Detaches a libc owner from its published native spill slot.
fn clear_stack_slot(emitter: &mut impl Emitter, slot: usize) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("str xzr, [sp, #{slot}]"));            // clear the released pointer slot
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov QWORD PTR [rsp + {slot}], 0"));   // clear the released pointer slot
        }
    }
}

/// Builds in slot `output` a NULL-terminated vector of `strdup()` copies of the `count` strings
/// of the vector in slot `vector`; a failed allocation leaves the title uninitialized.
pub fn emit_copy_c_vector(
    a: &mut Asm<'_, impl Emitter>, vector: usize, count: usize, output: usize, index: usize, failed: &str,
) {
    let ret = a.ret;
    let [t0, t1, t2, ..] = a.t;
    let (copy, done) = (a.fresh("copy"), a.fresh("copied"));
    let size = a.arg(0);
    a.load(size, count);
    a.addi(size, 1);
    a.shl(size, 3);
    a.e.bl_c("malloc");
    let rollback = a.fresh("rollback");
    let discard = a.fresh("discard");
    a.branch_const(Cond::Eq, ret, 0, failed);
    a.store(ret, output);
    a.li(t0, 0);
    a.store(t0, index);
    a.bind(&copy);
    a.load(t0, index);
    a.load(t1, count);
    a.branch(Cond::Ge, t0, t1, &done);
    a.load(t1, vector);
    a.shl(t0, 3);
    a.add(t1, t0);
    a.load_word(t2, t1, 0);
    let string = a.arg(0);
    a.mov(string, t2);
    a.e.bl_c("strdup");
    a.branch_const(Cond::Eq, ret, 0, &rollback);
    a.load(t0, index);
    a.load(t1, output);
    a.shl(t0, 3);
    a.add(t1, t0);
    a.store_word(ret, t1, 0);
    a.load(t0, index);
    a.addi(t0, 1);
    a.store(t0, index);
    abi::emit_jump(a.e, &copy);
    // Only the initialized prefix belongs to the failing copy.
    a.bind(&rollback);
    a.load(t0, index);
    a.branch_const(Cond::Eq, t0, 0, &discard);
    a.subi(t0, 1);
    a.store(t0, index);
    a.load(t1, output);
    a.shl(t0, 3);
    a.add(t1, t0);
    a.load_word(string, t1, 0);
    a.e.bl_c("free");
    abi::emit_jump(a.e, &rollback);
    a.bind(&discard);
    emit_free_c_buffer(a, output);
    abi::emit_jump(a.e, failed);
    a.bind(&done);
    a.load(t0, count);
    a.load(t1, output);
    a.shl(t0, 3);
    a.add(t1, t0);
    a.li(t2, 0);
    a.store_word(t2, t1, 0);
}

/// Allocate a temporary libc string from a pointer and a byte length in frame slots.
pub fn emit_copy_c_string(
    a: &mut Asm<'_, impl Emitter>, path_slot: usize, length_slot: usize, output: usize, failed: &str,
) {
    let ret = a.ret;
    let [t0, t1, t2, ..] = a.t;
    let size = a.arg(0);
    a.load(size, length_slot);
    a.addi(size, 1);
    a.e.bl_c("malloc");
    a.branch_const(Cond::Eq, ret, 0, failed);
    a.store(ret, output);
    let (destination, source, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(destination, ret);
    a.load(source, path_slot);
    a.load(count, length_slot);
    a.e.bl_c("memcpy");
    a.load(t0, output);
    a.load(t1, length_slot);
    a.li(t2, 0);
    a.strb(t2, t0, t1);
}

/// Release a libc allocation held in a portable assembler frame slot.
pub fn emit_free_c_buffer(a: &mut Asm<'_, impl Emitter>, slot: usize) {
    let block = a.arg(0);
    a.load(block, slot);
    a.e.bl_c("free");
}
