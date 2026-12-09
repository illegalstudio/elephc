//! Purpose:
//! Orders a hash table's insertion chain with the shared zend_sort engine, for `asort`, `arsort`,
//! `ksort`, `krsort` and `natsort`.
//!
//! Called from:
//! - `super::emit_float_sort()`; the hash sort entry points (`hash_sort/`) branch to
//!   `__rt_hash_sort_zs` for every native (non-user) mode.
//!
//! Key details:
//! - The engine is the one `sort()` and the callback prelude run: insertion up to 16, quicksort
//!   with a 3/5-point pivot, original-chain-position tiebreak. Elements that compare equal, or
//!   that php's non-transitive comparisons leave in a cycle (`2`, `"2"`, `true`, `"abc"`), land
//!   where php puts them, which a stable merge sort does not guarantee.
//! - The table is not touched while ordering: an array of entry addresses (in chain order) is
//!   sorted, converted to slot indices, and written back as `prev`/`next` links plus head and tail.
//!   No bucket, payload or refcount moves.
//! - The sort mode word rides through the engine as the comparators' third argument. The
//!   comparator is `__rt_hash_sort_compare_entries` (php's value, key and natural rules), reversed
//!   when the mode's bit 0 asks for a descending order (`php_array_reverse_*` is `-compare`).

use super::asm::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Hash table header offsets (`hash_layout`): live count, insertion-chain head, tail, entry storage.
const COUNT: usize = 0;
const HEAD: usize = 24;
const TAIL: usize = 32;
const ENTRIES: usize = 40;
/// Entry layout: 64-byte slots with the chain links at +48 (prev) and +56 (next).
const ENTRY_SHIFT: u8 = 6;
const PREV: usize = 48;
const NEXT: usize = 56;

/// Emits the direction-aware entry comparator and the table entry point.
pub(super) fn emit_hash_sort(a: &mut Asm<'_>) {
    emit_compare(a.emitter);
    super::emit_entry(a, "__rt_hash_sort_zs_run", "__rt_hash_sort_zs_compare", "__rt_hash_sort_zs_compare");
    emit_entry(a);
}

/// `(entry a, entry b, mode)`: php's comparison of two entries, negated for a descending mode.
fn emit_compare(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_zs_compare ---");
    emitter.label_global("__rt_hash_sort_zs_compare");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #32");                             // frame for the saved mode and the frame record
            emitter.instruction("stp x29, x30, [sp, #16]");                     // save the frame record across the nested call
            emitter.instruction("add x29, sp, #16");                            // establish the comparator frame
            emitter.instruction("str x2, [sp]");                                // keep the mode for the direction test
            emitter.instruction("bl __rt_hash_sort_compare_entries");           // php's ordering of the two entries
            emitter.instruction("ldr x9, [sp]");                                // reload the mode
            emitter.instruction("tbz x9, #0, __rt_hash_sort_zs_compare_done");  // ascending modes keep the result
            emitter.instruction("neg x0, x0");                                  // descending reverses php's result
            emitter.label("__rt_hash_sort_zs_compare_done");
            emitter.instruction("ldp x29, x30, [sp, #16]");                     // restore the frame record
            emitter.instruction("add sp, sp, #32");                             // release the comparator frame
            emitter.instruction("ret");                                         // return the ordering
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the comparator frame
            emitter.instruction("push rdx");                                    // keep the mode for the direction test
            emitter.instruction("sub rsp, 8");                                  // keep the stack 16-byte aligned for the call
            emitter.instruction("call __rt_hash_sort_compare_entries");         // php's ordering of the two entries
            emitter.instruction("mov rcx, QWORD PTR [rsp + 8]");                // reload the mode
            emitter.instruction("test rcx, 1");                                 // bit 0 selects a descending order
            emitter.instruction("jz __rt_hash_sort_zs_compare_done");           // ascending modes keep the result
            emitter.instruction("neg rax");                                     // descending reverses php's result
            emitter.label("__rt_hash_sort_zs_compare_done");
            emitter.instruction("add rsp, 8");                                  // drop the alignment pad
            emitter.instruction("pop rdx");                                     // drop the saved mode
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // return the ordering
        }
    }
}

/// `(table, mode)` with at least two live entries: sorts the insertion chain, then relinks it.
fn emit_entry(a: &mut Asm<'_>) {
    let l = "__rt_hash_sort_zs";
    a.begin(l);
    a.save(8, 0);
    a.save(16, 1);
    a.read(2, 0, COUNT);
    a.save(24, 2);
    // -- one buffer: a fake array header followed by one address per live entry --
    a.load(0, 24);
    a.shift(0, 3, true);
    a.offset(0, 24);
    a.emitter.bl_c("malloc");                                                   // allocate the entry-address array
    a.save_result(32);
    a.cmp_result(Cond::Ne, &format!("{l}_allocated"));
    a.jump("__rt_heap_allocation_failed");
    a.label(&format!("{l}_allocated"));
    a.load(0, 32);
    a.load(1, 24);
    a.write(1, 0, 0);
    // -- walk the chain from its head, recording each entry's address --
    a.load(3, 8);
    a.read(3, 3, HEAD);
    a.load(4, 8);
    a.read(4, 4, ENTRIES);
    a.save(48, 4);
    a.load(2, 32);
    a.offset(2, 24);
    a.load(1, 24);
    a.imm(0, 0);
    a.label(&format!("{l}_walk"));
    a.mov(5, 3);
    a.shift(5, ENTRY_SHIFT, true);
    a.combine(5, 4, false);
    a.write(5, 2, 0);
    a.read(3, 5, NEXT);
    a.offset(2, 8);
    a.offset(0, 1);
    a.cmp(0, 1, Cond::Lt, &format!("{l}_walk"));
    // -- order the addresses with the shared engine; the mode is the comparators' third argument --
    a.load(0, 32);
    a.imm(1, 0);
    a.load(2, 16);
    abi::emit_call_label(a.emitter, "__rt_hash_sort_zs_run");
    // -- addresses become slot indices --
    a.load(2, 32);
    a.offset(2, 24);
    a.load(4, 48);
    a.load(1, 24);
    a.imm(0, 0);
    a.label(&format!("{l}_indices"));
    a.read(5, 2, 0);
    a.combine(5, 4, true);
    a.shift(5, ENTRY_SHIFT, false);
    a.write(5, 2, 0);
    a.offset(2, 8);
    a.offset(0, 1);
    a.cmp(0, 1, Cond::Lt, &format!("{l}_indices"));
    // -- rewrite the prev/next links in sorted order --
    a.load(0, 32);
    a.offset(0, 24);
    a.load(1, 24);
    a.shift(1, 3, true);
    a.combine(1, 0, false);
    a.imm(2, -1);
    a.label(&format!("{l}_relink"));
    a.read(3, 0, 0);
    a.imm(4, -1);
    a.offset(0, 8);
    a.cmp(0, 1, Cond::Ge, &format!("{l}_last"));
    a.read(4, 0, 0);
    a.label(&format!("{l}_last"));
    a.load(5, 48);
    a.shift(3, ENTRY_SHIFT, true);
    a.combine(5, 3, false);
    a.shift(3, ENTRY_SHIFT, false);
    a.write(2, 5, PREV);
    a.write(4, 5, NEXT);
    a.mov(2, 3);
    a.cmp(0, 1, Cond::Lt, &format!("{l}_relink"));
    // -- publish the new tail and head --
    a.load(3, 8);
    a.write(2, 3, TAIL);
    a.load(0, 32);
    a.offset(0, 24);
    a.read(4, 0, 0);
    a.write(4, 3, HEAD);
    a.load(0, 32);
    a.emitter.bl_c("free");                                                     // release the entry-address array
    abi::emit_load_int_immediate(a.emitter, abi::int_result_reg(a.emitter), 1);
    a.ret();
}
