//! Purpose:
//! Emits scalar and boxed `array_multisort` runtime helpers over two parallel indexed arrays.
//! Orders rows by the first array and uses the second array to break equal-key ties.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Both helpers sort a permutation of row indices through the shared stable `__rt_merge_sort`
//!   (`O(n log n)` comparisons whatever the input), then apply that permutation to both arrays,
//!   so the former quadratic tandem bubble sort is gone on every target.
//! - The scalar thunk compares signed integer slots directly; the boxed thunk calls the shared
//!   PHP Mixed comparator after codegen validates scalar tags.
//! - Both helpers reject unequal lengths before moving any slot, and only exchange slot owners
//!   (plain word copies), so Mixed cell reference counts never change.
//! - The scratch buffers (index permutation plus a copy of each array) are `malloc`ed outside
//!   the PHP heap and released before returning.

use super::float_sort::asm::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const ARR1: usize = 8;
const ARR2: usize = 16;
const THUNK: usize = 24;
const COUNT: usize = 32;
const ALLOC: usize = 40;
const IDX: usize = 48;
const COPY1: usize = 56;
const COPY2: usize = 64;
const CURSOR: usize = 72;

/// array_multisort: sort arr1 ascending in place, reordering arr2 in tandem.
/// Input:  x0 = arr1 pointer (primary sort key), x1 = arr2 pointer (reordered to match)
/// Output: x0 = one on success, zero for unequal lengths
///
/// Lexicographic stable merge sort of the row indices: rows are compared by arr1 and then arr2,
/// and both arrays are permuted together. Returns one for success and zero when the lengths differ.
/// Emits the shared driver, the scalar and boxed entry stubs and their two comparison thunks.
pub fn emit_array_multisort(emitter: &mut Emitter) {
    emit_entry_stub(emitter, "__rt_array_multisort", "__rt_msort_cmp_rows_int");
    emit_entry_stub(emitter, "__rt_array_multisort_boxed", "__rt_msort_cmp_rows_boxed");
    emit_driver(emitter);
    emit_int_rows_thunk(emitter);
    emit_boxed_rows_thunk(emitter);
}

/// Emits an entry stub that adds the row comparison thunk and tail-calls the shared driver.
///
/// Input: AArch64 `x0`/`x1` or x86_64 `rdi`/`rsi` = the two array payload pointers.
fn emit_entry_stub(emitter: &mut Emitter, label: &str, thunk: &str) {
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", label));
    emitter.label_global(label);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x2", thunk);
            emitter.instruction("b __rt_array_multisort_run");                  // tail-call the shared driver with the row comparison thunk
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "rdx", thunk);
            emitter.instruction("jmp __rt_array_multisort_run");                // tail-jump into the shared driver with the row comparison thunk
        }
    }
}

/// Emits the shared driver `__rt_array_multisort_run(arr1, arr2, thunk)`.
///
/// It checks both lengths, builds the identity permutation, sorts it with `__rt_merge_sort`
/// (thunk arguments: the two payload slot bases), then rewrites both arrays through copies of
/// their original slots. Identical receivers (one shared payload) are permuted only once.
fn emit_driver(emitter: &mut Emitter) {
    let mut a = Asm { emitter };
    a.begin("__rt_array_multisort_run");
    a.save(ARR1, 0);
    a.save(ARR2, 1);
    a.save(THUNK, 2);
    // -- PHP requires every sorted array to have equal length --
    a.read(3, 0, 0);
    a.read(4, 1, 0);
    a.cmp(3, 4, Cond::Ne, "__rt_array_multisort_mismatch");
    a.save(COUNT, 3);
    a.cmp_imm(3, 2, Cond::Lt, "__rt_array_multisort_ok");
    // -- one scratch block: the permutation plus a copy of each array's slots --
    a.load(0, COUNT);
    a.shift(0, 3, true);
    a.imm(1, 0);
    a.combine(1, 0, false);
    a.combine(0, 1, false);
    a.combine(0, 1, false);
    a.emitter.bl_c("malloc");                                                   // allocate permutation and slot copies outside the PHP heap
    a.save_result(ALLOC);
    a.cmp_result(Cond::Ne, "__rt_array_multisort_allocated");
    a.jump("__rt_heap_allocation_failed");
    a.label("__rt_array_multisort_allocated");
    a.load(0, ALLOC);
    a.save(IDX, 0);
    a.load(1, COUNT);
    a.shift(1, 3, true);
    a.combine(0, 1, false);
    a.save(COPY1, 0);
    a.combine(0, 1, false);
    a.save(COPY2, 0);
    // -- identity permutation, and a snapshot of both arrays' slots --
    a.imm(0, 0);
    a.save(CURSOR, 0);
    a.label("__rt_array_multisort_fill");
    a.load(0, CURSOR);
    a.load(1, COUNT);
    a.cmp(0, 1, Cond::Ge, "__rt_array_multisort_sort");
    a.load(2, IDX);
    a.index(2, 2, 0);
    a.write(0, 2, 0);
    a.load(2, ARR1);
    a.offset(2, 24);
    a.index(2, 2, 0);
    a.read(3, 2, 0);
    a.load(4, COPY1);
    a.index(4, 4, 0);
    a.write(3, 4, 0);
    a.load(2, ARR2);
    a.offset(2, 24);
    a.index(2, 2, 0);
    a.read(3, 2, 0);
    a.load(4, COPY2);
    a.index(4, 4, 0);
    a.write(3, 4, 0);
    a.offset(0, 1);
    a.save(CURSOR, 0);
    a.jump("__rt_array_multisort_fill");
    // -- stable merge sort of the row indices by (arr1, arr2) --
    a.label("__rt_array_multisort_sort");
    a.load(0, IDX);
    a.load(1, COUNT);
    a.shift(1, 3, true);
    a.imm(2, 8);
    a.load(3, THUNK);
    a.load(4, ARR1);
    a.offset(4, 24);
    a.load(5, ARR2);
    a.offset(5, 24);
    abi::emit_call_label(a.emitter, "__rt_merge_sort");
    // -- apply the permutation to both arrays: arr[i] = copy[idx[i]] --
    a.imm(0, 0);
    a.save(CURSOR, 0);
    a.label("__rt_array_multisort_apply");
    a.load(0, CURSOR);
    a.load(1, COUNT);
    a.cmp(0, 1, Cond::Ge, "__rt_array_multisort_release");
    a.load(2, IDX);
    a.index(2, 2, 0);
    a.read(3, 2, 0);
    a.load(4, COPY1);
    a.index(4, 4, 3);
    a.read(5, 4, 0);
    a.load(4, ARR1);
    a.offset(4, 24);
    a.index(4, 4, 0);
    a.write(5, 4, 0);
    a.load(4, ARR1);
    a.load(5, ARR2);
    a.cmp(4, 5, Cond::Eq, "__rt_array_multisort_applied");
    a.load(4, COPY2);
    a.index(4, 4, 3);
    a.read(5, 4, 0);
    a.load(4, ARR2);
    a.offset(4, 24);
    a.index(4, 4, 0);
    a.write(5, 4, 0);
    a.label("__rt_array_multisort_applied");
    a.offset(0, 1);
    a.save(CURSOR, 0);
    a.jump("__rt_array_multisort_apply");
    a.label("__rt_array_multisort_release");
    a.load(0, ALLOC);
    a.emitter.bl_c("free");                                                     // release the permutation and slot copies
    a.label("__rt_array_multisort_ok");
    let result = abi::int_result_reg(a.emitter);
    abi::emit_load_int_immediate(a.emitter, result, 1);
    a.ret();
    a.label("__rt_array_multisort_mismatch");
    let result = abi::int_result_reg(a.emitter);
    abi::emit_load_int_immediate(a.emitter, result, 0);
    a.ret();
}

/// Emits the scalar row comparison thunk: `thunk(pa, pb, keys1, keys2) -> int`.
///
/// `pa`/`pb` point at two row-index slots; the keys are signed integer slot bases. The result
/// is above zero when row `*pa` must move behind row `*pb`, comparing arr1 then arr2.
fn emit_int_rows_thunk(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: __rt_msort_cmp_rows_int ---");
    emitter.label_global("__rt_msort_cmp_rows_int");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x0]");                                // x9 = left row index
            emitter.instruction("ldr x10, [x1]");                               // x10 = right row index
            emitter.instruction("ldr x11, [x2, x9, lsl #3]");                   // x11 = left primary key
            emitter.instruction("ldr x12, [x2, x10, lsl #3]");                  // x12 = right primary key
            emitter.instruction("cmp x11, x12");                                // compare the primary keys as signed integers
            emitter.instruction("cset x0, gt");                                 // x0 = 1 when the left row sorts after the right row
            emitter.instruction("cset x13, lt");                                // x13 = 1 when the left row sorts before the right row
            emitter.instruction("subs x0, x0, x13");                            // x0 = three-way primary result, flags set for non-zero
            emitter.instruction("b.ne __rt_msort_cmp_rows_int_done");           // a decided primary comparison needs no tie-break
            emitter.instruction("ldr x11, [x3, x9, lsl #3]");                   // x11 = left secondary key
            emitter.instruction("ldr x12, [x3, x10, lsl #3]");                  // x12 = right secondary key
            emitter.instruction("cmp x11, x12");                                // compare the secondary keys as signed integers
            emitter.instruction("cset x0, gt");                                 // x0 = 1 when the left row sorts after the right row
            emitter.instruction("cset x13, lt");                                // x13 = 1 when the left row sorts before the right row
            emitter.instruction("sub x0, x0, x13");                             // x0 = three-way secondary result
            emitter.label("__rt_msort_cmp_rows_int_done");
            emitter.instruction("ret");                                         // return the comparison to the merge loop
        }
        Arch::X86_64 => {
            emitter.instruction("mov r8, QWORD PTR [rdi]");                     // r8 = left row index
            emitter.instruction("mov r9, QWORD PTR [rsi]");                     // r9 = right row index
            emitter.instruction("mov r10, QWORD PTR [rdx + r8 * 8]");           // r10 = left primary key
            emitter.instruction("mov r11, QWORD PTR [rdx + r9 * 8]");           // r11 = right primary key
            emitter.instruction("xor eax, eax");                                // clear the result before setcc writes its low byte
            emitter.instruction("xor edx, edx");                                // clear the second flag register the same way
            emitter.instruction("cmp r10, r11");                                // compare the primary keys as signed integers
            emitter.instruction("setg al");                                     // al = 1 when the left row sorts after the right row
            emitter.instruction("setl dl");                                     // dl = 1 when the left row sorts before the right row
            emitter.instruction("sub rax, rdx");                                // rax = three-way primary result, flags set for non-zero
            emitter.instruction("jne __rt_msort_cmp_rows_int_done");            // a decided primary comparison needs no tie-break
            emitter.instruction("mov r10, QWORD PTR [rcx + r8 * 8]");           // r10 = left secondary key
            emitter.instruction("mov r11, QWORD PTR [rcx + r9 * 8]");           // r11 = right secondary key
            emitter.instruction("xor eax, eax");                                // clear the result before setcc writes its low byte
            emitter.instruction("xor edx, edx");                                // clear the second flag register the same way
            emitter.instruction("cmp r10, r11");                                // compare the secondary keys as signed integers
            emitter.instruction("setg al");                                     // al = 1 when the left row sorts after the right row
            emitter.instruction("setl dl");                                     // dl = 1 when the left row sorts before the right row
            emitter.instruction("sub rax, rdx");                                // rax = three-way secondary result
            emitter.label("__rt_msort_cmp_rows_int_done");
            emitter.instruction("ret");                                         // return the comparison to the merge loop
        }
    }
}

/// Emits the boxed row comparison thunk: `thunk(pa, pb, cells1, cells2) -> int`.
///
/// Same contract as the scalar thunk, but both key arrays hold boxed Mixed cells compared with
/// the shared PHP comparator `__rt_php_compare_slots`, which only borrows its two cells.
fn emit_boxed_rows_thunk(emitter: &mut Emitter) {
    const ROW_A: usize = 8;
    const ROW_B: usize = 16;
    const CELLS1: usize = 24;
    const CELLS2: usize = 32;
    let mut a = Asm { emitter };
    a.begin("__rt_msort_cmp_rows_boxed");
    a.read(4, 0, 0);
    a.read(5, 1, 0);
    a.save(ROW_A, 4);
    a.save(ROW_B, 5);
    a.save(CELLS1, 2);
    a.save(CELLS2, 3);
    // -- primary keys: arr1[rowA] against arr1[rowB] --
    a.load(2, CELLS1);
    a.load(4, ROW_A);
    a.index(2, 2, 4);
    a.read(0, 2, 0);
    a.load(2, CELLS1);
    a.load(5, ROW_B);
    a.index(2, 2, 5);
    a.read(1, 2, 0);
    abi::emit_call_label(a.emitter, "__rt_php_compare_slots");
    a.cmp_result(Cond::Ne, "__rt_msort_cmp_rows_boxed_done");
    // -- equal primary keys defer to the secondary array --
    a.load(2, CELLS2);
    a.load(4, ROW_A);
    a.index(2, 2, 4);
    a.read(0, 2, 0);
    a.load(2, CELLS2);
    a.load(5, ROW_B);
    a.index(2, 2, 5);
    a.read(1, 2, 0);
    abi::emit_call_label(a.emitter, "__rt_php_compare_slots");
    a.label("__rt_msort_cmp_rows_boxed_done");
    a.ret();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits the stable merge-sort driver, both thunks, length rejection
    /// and the slot-copy permutation, with no bubble-sort pass loop left behind.
    #[test]
    fn multisort_sorts_a_permutation_with_the_shared_merge_sort_on_every_target() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_array_multisort(&mut emitter);
            let asm = emitter.output();
            for label in [
                "__rt_array_multisort:",
                "__rt_array_multisort_boxed:",
                "__rt_array_multisort_run:",
                "__rt_msort_cmp_rows_int:",
                "__rt_msort_cmp_rows_boxed:",
                "__rt_array_multisort_mismatch:",
            ] {
                assert!(asm.contains(label), "{name}: {label}");
            }
            assert_eq!(asm.matches("__rt_php_compare_slots").count(), 2, "{name}");
            assert!(asm.contains("__rt_merge_sort"), "{name}");
            assert!(!asm.contains("_outer"), "{name}: no bubble pass loop");
            assert!(asm.contains(&Target::parse(name).unwrap().extern_symbol("malloc")), "{name}");
            assert!(asm.contains(&Target::parse(name).unwrap().extern_symbol("free")), "{name}");
        }
    }
}
