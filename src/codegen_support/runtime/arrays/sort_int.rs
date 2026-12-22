//! Purpose:
//! Emits the `__rt_sort_int` / `__rt_rsort_int` entry stubs and their integer comparison thunks.
//! Both sort an indexed array of 8-byte payload slots in place through `__rt_merge_sort`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Integers that compare equal are indistinguishable, so stability is not observable here;
//!   the shared merge sort still guarantees `O(n log n)` comparisons on every input, including
//!   sorted, reversed and all-equal arrays that made the former insertion sort quadratic.
//! - The thunk compares the two slots as signed 64-bit values. Pointer-sized payloads (objects)
//!   reach `usort` through `__rt_usort`, never through these thunks.
//! - The entry stubs finish on their own, without allocating, when the payload is already
//!   ordered, reverse ordered or at most `SMALL_SORT_LIMIT` elements long; only the rest is
//!   tail-called into the merge sort. They use caller-saved registers only and need no frame.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_sort_int` (ascending) or `__rt_rsort_int` (descending) and its comparison thunk.
///
/// Input: AArch64 `x0` / x86_64 `rdi` = indexed-array pointer. The payload is reordered in
/// place; arrays shorter than two elements return without allocating.
pub fn emit_sort_int(emitter: &mut Emitter, reverse: bool) {
    let label = if reverse { "__rt_rsort_int" } else { "__rt_sort_int" };
    let thunk = thunk_label(reverse);
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", label));
    emitter.label_global(label);
    match emitter.target.arch {
        Arch::AArch64 => emit_fast_paths_aarch64(emitter, label, reverse),
        Arch::X86_64 => emit_fast_paths_x86_64(emitter, label, reverse),
    }

    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", thunk));
    emitter.label_global(thunk);
    let (first, second) = if reverse { ("lt", "gt") } else { ("gt", "lt") };
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x0]");                                // x9 = left slot value
            emitter.instruction("ldr x10, [x1]");                               // x10 = right slot value
            emitter.instruction("cmp x9, x10");                                 // compare the two signed integers
            emitter.instruction(&format!("cset x0, {}", first));                // x0 = 1 when the left slot must move behind the right one
            emitter.instruction(&format!("cset x11, {}", second));              // x11 = 1 when the left slot is already ordered before it
            emitter.instruction("sub x0, x0, x11");                             // x0 = +1, 0 or -1 as the three-way result
            emitter.instruction("ret");                                         // return the comparison to the merge loop
        }
        Arch::X86_64 => {
            let (set_first, set_second) = if reverse { ("setl", "setg") } else { ("setg", "setl") };
            emitter.instruction("mov r8, QWORD PTR [rdi]");                     // r8 = left slot value
            emitter.instruction("mov r9, QWORD PTR [rsi]");                     // r9 = right slot value
            emitter.instruction("xor eax, eax");                                // clear the result before setcc writes its low byte
            emitter.instruction("xor edx, edx");                                // clear the second flag register the same way
            emitter.instruction("cmp r8, r9");                                  // compare the two signed integers
            emitter.instruction(&format!("{} al", set_first));                  // al = 1 when the left slot must move behind the right one
            emitter.instruction(&format!("{} dl", set_second));                 // dl = 1 when the left slot is already ordered before it
            emitter.instruction("sub rax, rdx");                                // rax = +1, 0 or -1 as the three-way result
            emitter.instruction("ret");                                         // return the comparison to the merge loop
        }
    }
}

/// Largest payload sorted by in-place insertion instead of the allocating merge sort.
const SMALL_SORT_LIMIT: usize = 16;

/// Emits the AArch64 entry stub of an integer sort.
///
/// `x0` holds the array. A payload already in the requested order returns at once, one in the
/// opposite order is reversed in place, at most `SMALL_SORT_LIMIT` elements are insertion
/// sorted, and everything else tail-calls `__rt_merge_sort`. Only the last path allocates, and
/// only caller-saved registers are used, so the stub needs no frame.
fn emit_fast_paths_aarch64(emitter: &mut Emitter, label: &str, reverse: bool) {
    let (out_of_order, against_reverse, in_place) =
        if reverse { ("b.lt", "b.gt", "b.ge") } else { ("b.gt", "b.lt", "b.le") };
    let done = format!("{label}_done");
    let sorted_loop = format!("{label}_sorted_loop");
    let not_sorted = format!("{label}_not_sorted");
    let reversed_loop = format!("{label}_reversed_loop");
    let reverse_in_place = format!("{label}_reverse_in_place");
    let swap_loop = format!("{label}_swap_loop");
    let not_reversed = format!("{label}_not_reversed");
    let small_outer = format!("{label}_small_outer");
    let small_inner = format!("{label}_small_inner");
    let small_insert = format!("{label}_small_insert");
    let merge = format!("{label}_merge");

    emitter.instruction("ldr x1, [x0]");                                        // x1 = element count from the array header
    emitter.instruction("add x0, x0, #24");                                     // x0 = first payload slot, past the array header
    emitter.instruction("cmp x1, #2");                                          // arrays shorter than two elements are already sorted
    emitter.instruction(&format!("b.lt {done}"));                               // nothing to do for zero or one element

    // -- a payload already in the requested order needs no work --
    emitter.instruction("ldr x11, [x0]");                                       // x11 = previous element
    emitter.instruction("mov x10, #1");                                         // x10 = index of the current element
    emitter.label(&sorted_loop);
    emitter.instruction("cmp x10, x1");                                         // has every adjacent pair been checked?
    emitter.instruction(&format!("b.ge {done}"));                               // the payload was already ordered
    emitter.instruction("ldr x12, [x0, x10, lsl #3]");                          // x12 = current element
    emitter.instruction("cmp x11, x12");                                        // compare the adjacent pair
    emitter.instruction(&format!("{out_of_order} {not_sorted}"));               // this pair is not in the requested order
    emitter.instruction("mov x11, x12");                                        // the current element becomes the previous one
    emitter.instruction("add x10, x10, #1");                                    // advance to the next pair
    emitter.instruction(&format!("b {sorted_loop}"));                           // continue the order check
    emitter.label(&not_sorted);

    // -- a payload in the opposite order only needs reversing: equal integers are identical --
    emitter.instruction("ldr x11, [x0]");                                       // x11 = previous element
    emitter.instruction("mov x10, #1");                                         // x10 = index of the current element
    emitter.label(&reversed_loop);
    emitter.instruction("cmp x10, x1");                                         // has every adjacent pair been checked?
    emitter.instruction(&format!("b.ge {reverse_in_place}"));                   // the whole payload is in the opposite order
    emitter.instruction("ldr x12, [x0, x10, lsl #3]");                          // x12 = current element
    emitter.instruction("cmp x11, x12");                                        // compare the adjacent pair
    emitter.instruction(&format!("{against_reverse} {not_reversed}"));          // this pair breaks the opposite order
    emitter.instruction("mov x11, x12");                                        // the current element becomes the previous one
    emitter.instruction("add x10, x10, #1");                                    // advance to the next pair
    emitter.instruction(&format!("b {reversed_loop}"));                         // continue the opposite-order check
    emitter.label(&reverse_in_place);
    emitter.instruction("mov x10, #0");                                         // x10 = left cursor
    emitter.instruction("sub x11, x1, #1");                                     // x11 = right cursor
    emitter.label(&swap_loop);
    emitter.instruction("cmp x10, x11");                                        // have the cursors met?
    emitter.instruction(&format!("b.ge {done}"));                               // the payload is reversed
    emitter.instruction("ldr x12, [x0, x10, lsl #3]");                          // x12 = left element
    emitter.instruction("ldr x13, [x0, x11, lsl #3]");                          // x13 = right element
    emitter.instruction("str x13, [x0, x10, lsl #3]");                          // store the right element on the left
    emitter.instruction("str x12, [x0, x11, lsl #3]");                          // store the left element on the right
    emitter.instruction("add x10, x10, #1");                                    // advance the left cursor
    emitter.instruction("sub x11, x11, #1");                                    // retreat the right cursor
    emitter.instruction(&format!("b {swap_loop}"));                             // swap the next pair
    emitter.label(&not_reversed);

    // -- small payloads: insertion sort in place, without the scratch allocation --
    emitter.instruction(&format!("cmp x1, #{SMALL_SORT_LIMIT}"));               // is the payload small enough for insertion sort?
    emitter.instruction(&format!("b.gt {merge}"));                              // larger payloads use the merge sort
    emitter.instruction("mov x10, #1");                                         // x10 = index of the element being inserted
    emitter.label(&small_outer);
    emitter.instruction("cmp x10, x1");                                         // has every element been inserted?
    emitter.instruction(&format!("b.ge {done}"));                               // the payload is sorted
    emitter.instruction("ldr x12, [x0, x10, lsl #3]");                          // x12 = key to insert
    emitter.instruction("mov x11, x10");                                        // x11 = hole left by the key
    emitter.label(&small_inner);
    emitter.instruction(&format!("cbz x11, {small_insert}"));                   // the hole reached the first slot
    emitter.instruction("sub x13, x11, #1");                                    // x13 = slot left of the hole
    emitter.instruction("ldr x14, [x0, x13, lsl #3]");                          // x14 = element left of the hole
    emitter.instruction("cmp x14, x12");                                        // compare it with the key
    emitter.instruction(&format!("{in_place} {small_insert}"));                 // the key belongs in the hole
    emitter.instruction("str x14, [x0, x11, lsl #3]");                          // shift the element into the hole
    emitter.instruction("mov x11, x13");                                        // move the hole left
    emitter.instruction(&format!("b {small_inner}"));                           // check the next element
    emitter.label(&small_insert);
    emitter.instruction("str x12, [x0, x11, lsl #3]");                          // drop the key into the hole
    emitter.instruction("add x10, x10, #1");                                    // advance to the next element
    emitter.instruction(&format!("b {small_outer}"));                           // continue inserting
    emitter.label(&done);
    emitter.instruction("ret");                                                 // the payload is sorted and nothing was allocated

    emitter.label(&merge);
    emitter.instruction("lsl x1, x1, #3");                                      // x1 = payload size in bytes (8-byte slots)
    emitter.instruction("mov x2, #8");                                          // element size in bytes
    abi::emit_symbol_address(emitter, "x3", thunk_label(reverse));
    emitter.instruction("mov x4, #0");                                          // no user comparator for a plain sort
    emitter.instruction("mov x5, #0");                                          // no capture environment either
    emitter.instruction("b __rt_merge_sort");                                   // tail-call the shared stable merge sort
}

/// Emits the x86_64 entry stub of an integer sort.
///
/// `rdi` holds the array; the paths and their order are those of `emit_fast_paths_aarch64`.
fn emit_fast_paths_x86_64(emitter: &mut Emitter, label: &str, reverse: bool) {
    let (out_of_order, against_reverse, in_place) =
        if reverse { ("jl", "jg", "jge") } else { ("jg", "jl", "jle") };
    let done = format!("{label}_done");
    let sorted_loop = format!("{label}_sorted_loop");
    let not_sorted = format!("{label}_not_sorted");
    let reversed_loop = format!("{label}_reversed_loop");
    let reverse_in_place = format!("{label}_reverse_in_place");
    let swap_loop = format!("{label}_swap_loop");
    let not_reversed = format!("{label}_not_reversed");
    let small_outer = format!("{label}_small_outer");
    let small_inner = format!("{label}_small_inner");
    let small_insert = format!("{label}_small_insert");
    let merge = format!("{label}_merge");

    emitter.instruction("mov rsi, QWORD PTR [rdi]");                            // rsi = element count from the array header
    emitter.instruction("add rdi, 24");                                         // rdi = first payload slot, past the array header
    emitter.instruction("cmp rsi, 2");                                          // arrays shorter than two elements are already sorted
    emitter.instruction(&format!("jl {done}"));                                 // nothing to do for zero or one element

    // -- a payload already in the requested order needs no work --
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // rax = previous element
    emitter.instruction("mov rcx, 1");                                          // rcx = index of the current element
    emitter.label(&sorted_loop);
    emitter.instruction("cmp rcx, rsi");                                        // has every adjacent pair been checked?
    emitter.instruction(&format!("jge {done}"));                                // the payload was already ordered
    emitter.instruction("mov rdx, QWORD PTR [rdi + rcx * 8]");                  // rdx = current element
    emitter.instruction("cmp rax, rdx");                                        // compare the adjacent pair
    emitter.instruction(&format!("{out_of_order} {not_sorted}"));               // this pair is not in the requested order
    emitter.instruction("mov rax, rdx");                                        // the current element becomes the previous one
    emitter.instruction("add rcx, 1");                                          // advance to the next pair
    emitter.instruction(&format!("jmp {sorted_loop}"));                         // continue the order check
    emitter.label(&not_sorted);

    // -- a payload in the opposite order only needs reversing: equal integers are identical --
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // rax = previous element
    emitter.instruction("mov rcx, 1");                                          // rcx = index of the current element
    emitter.label(&reversed_loop);
    emitter.instruction("cmp rcx, rsi");                                        // has every adjacent pair been checked?
    emitter.instruction(&format!("jge {reverse_in_place}"));                    // the whole payload is in the opposite order
    emitter.instruction("mov rdx, QWORD PTR [rdi + rcx * 8]");                  // rdx = current element
    emitter.instruction("cmp rax, rdx");                                        // compare the adjacent pair
    emitter.instruction(&format!("{against_reverse} {not_reversed}"));          // this pair breaks the opposite order
    emitter.instruction("mov rax, rdx");                                        // the current element becomes the previous one
    emitter.instruction("add rcx, 1");                                          // advance to the next pair
    emitter.instruction(&format!("jmp {reversed_loop}"));                       // continue the opposite-order check
    emitter.label(&reverse_in_place);
    emitter.instruction("xor ecx, ecx");                                        // rcx = left cursor
    emitter.instruction("lea rdx, [rsi - 1]");                                  // rdx = right cursor
    emitter.label(&swap_loop);
    emitter.instruction("cmp rcx, rdx");                                        // have the cursors met?
    emitter.instruction(&format!("jge {done}"));                                // the payload is reversed
    emitter.instruction("mov rax, QWORD PTR [rdi + rcx * 8]");                  // rax = left element
    emitter.instruction("mov r8, QWORD PTR [rdi + rdx * 8]");                   // r8 = right element
    emitter.instruction("mov QWORD PTR [rdi + rcx * 8], r8");                   // store the right element on the left
    emitter.instruction("mov QWORD PTR [rdi + rdx * 8], rax");                  // store the left element on the right
    emitter.instruction("add rcx, 1");                                          // advance the left cursor
    emitter.instruction("sub rdx, 1");                                          // retreat the right cursor
    emitter.instruction(&format!("jmp {swap_loop}"));                           // swap the next pair
    emitter.label(&not_reversed);

    // -- small payloads: insertion sort in place, without the scratch allocation --
    emitter.instruction(&format!("cmp rsi, {SMALL_SORT_LIMIT}"));               // is the payload small enough for insertion sort?
    emitter.instruction(&format!("jg {merge}"));                                // larger payloads use the merge sort
    emitter.instruction("mov rcx, 1");                                          // rcx = index of the element being inserted
    emitter.label(&small_outer);
    emitter.instruction("cmp rcx, rsi");                                        // has every element been inserted?
    emitter.instruction(&format!("jge {done}"));                                // the payload is sorted
    emitter.instruction("mov rax, QWORD PTR [rdi + rcx * 8]");                  // rax = key to insert
    emitter.instruction("mov rdx, rcx");                                        // rdx = hole left by the key
    emitter.label(&small_inner);
    emitter.instruction("test rdx, rdx");                                       // is the hole the first slot?
    emitter.instruction(&format!("jz {small_insert}"));                         // nothing left to shift
    emitter.instruction("mov r8, QWORD PTR [rdi + rdx * 8 - 8]");               // r8 = element left of the hole
    emitter.instruction("cmp r8, rax");                                         // compare it with the key
    emitter.instruction(&format!("{in_place} {small_insert}"));                 // the key belongs in the hole
    emitter.instruction("mov QWORD PTR [rdi + rdx * 8], r8");                   // shift the element into the hole
    emitter.instruction("sub rdx, 1");                                          // move the hole left
    emitter.instruction(&format!("jmp {small_inner}"));                         // check the next element
    emitter.label(&small_insert);
    emitter.instruction("mov QWORD PTR [rdi + rdx * 8], rax");                  // drop the key into the hole
    emitter.instruction("add rcx, 1");                                          // advance to the next element
    emitter.instruction(&format!("jmp {small_outer}"));                         // continue inserting
    emitter.label(&done);
    emitter.instruction("ret");                                                 // the payload is sorted and nothing was allocated

    emitter.label(&merge);
    emitter.instruction("shl rsi, 3");                                          // rsi = payload size in bytes (8-byte slots)
    emitter.instruction("mov edx, 8");                                          // element size in bytes
    abi::emit_symbol_address(emitter, "rcx", thunk_label(reverse));
    emitter.instruction("xor r8d, r8d");                                        // no user comparator for a plain sort
    emitter.instruction("xor r9d, r9d");                                        // no capture environment either
    emitter.instruction("jmp __rt_merge_sort");                                 // tail-jump into the shared stable merge sort
}

/// Names the comparison thunk of the ascending or descending integer sort.
fn thunk_label(reverse: bool) -> &'static str {
    if reverse {
        "__rt_msort_cmp_int_desc"
    } else {
        "__rt_msort_cmp_int_asc"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Both integer sorts keep their allocation-free paths on every target: the order check,
    /// the in-place reversal and the small-payload insertion all come before the only jump to
    /// the allocating merge sort.
    #[test]
    fn integer_sort_fast_paths_precede_the_merge_sort_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            for (reverse, label) in [(false, "__rt_sort_int"), (true, "__rt_rsort_int")] {
                let mut emitter = Emitter::new(target);
                emit_sort_int(&mut emitter, reverse);
                let asm = emitter.output();
                let lines: Vec<&str> = asm.lines().map(str::trim).collect();
                let position = |needle: &str| {
                    lines
                        .iter()
                        .position(|line| line.starts_with(needle))
                        .unwrap_or_else(|| panic!("{name} {label}: no `{needle}` in\n{asm}"))
                };
                let merge = lines
                    .iter()
                    .position(|line| {
                        line.starts_with("b __rt_merge_sort") || line.starts_with("jmp __rt_merge_sort")
                    })
                    .unwrap_or_else(|| panic!("{name} {label}: no tail-call"));
                for path in ["_sorted_loop:", "_swap_loop:", "_small_outer:", "_done:"] {
                    assert!(position(&format!("{label}{path}")) < merge, "{name}: {label}{path}");
                }
                let limit = match target.arch {
                    Arch::AArch64 => format!("cmp x1, #{SMALL_SORT_LIMIT}"),
                    Arch::X86_64 => format!("cmp rsi, {SMALL_SORT_LIMIT}"),
                };
                assert!(position(&limit) < merge, "{name} {label}");
            }
        }
    }
}
