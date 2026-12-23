//! Purpose:
//! Emits `__rt_sort_int` / `__rt_rsort_int`, the in-place sorts of an indexed array of 8-byte
//! integer slots used by `sort()`, `rsort()` and pure `<=>` `usort()` comparators.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Integers that compare equal are indistinguishable, so stability is not observable here.
//! - A payload already in the requested order returns at once and one in the opposite order is
//!   reversed in place. Otherwise runs of `RUN_LENGTH` elements are insertion sorted in place;
//!   a payload that is a single run is then done, without any allocation.
//! - Longer payloads are merged bottom-up by `merge`, which compares the slots directly instead
//!   of going through the comparison thunk of `__rt_merge_sort`.

mod merge;

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Length of the insertion-sorted runs the merge starts from, and the largest payload sorted
/// without allocating.
const RUN_LENGTH: usize = 16;

/// Emits `__rt_sort_int` (ascending) or `__rt_rsort_int` (descending).
///
/// Input: AArch64 `x0` / x86_64 `rdi` = indexed-array pointer. The payload is reordered in
/// place.
pub fn emit_sort_int(emitter: &mut Emitter, reverse: bool) {
    let label = if reverse { "__rt_rsort_int" } else { "__rt_sort_int" };
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", label));
    emitter.label_global(label);
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter, label, reverse),
        Arch::X86_64 => emit_x86_64(emitter, label, reverse),
    }
}

/// Emits the AArch64 sort: the order checks and the insertion-sorted runs as a frameless leaf,
/// then the merge passes. Only caller-saved registers are used before the merge.
fn emit_aarch64(emitter: &mut Emitter, label: &str, reverse: bool) {
    let (out_of_order, against_reverse, in_place) =
        if reverse { ("b.lt", "b.gt", "b.ge") } else { ("b.gt", "b.lt", "b.le") };
    let done = format!("{label}_done");
    let sorted_loop = format!("{label}_sorted_loop");
    let not_sorted = format!("{label}_not_sorted");
    let reversed_loop = format!("{label}_reversed_loop");
    let reverse_in_place = format!("{label}_reverse_in_place");
    let swap_loop = format!("{label}_swap_loop");
    let not_reversed = format!("{label}_not_reversed");
    let block_loop = format!("{label}_block_loop");
    let blocks_done = format!("{label}_blocks_done");
    let small_outer = format!("{label}_small_outer");
    let small_inner = format!("{label}_small_inner");
    let small_insert = format!("{label}_small_insert");
    let block_end = format!("{label}_block_end");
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

    // -- insertion sort each run of the payload in place --
    emitter.instruction("mov x9, #0");                                          // x9 = first index of the run
    emitter.label(&block_loop);
    emitter.instruction("cmp x9, x1");                                          // has every run been sorted?
    emitter.instruction(&format!("b.ge {blocks_done}"));                        // all runs are sorted
    emitter.instruction(&format!("add x10, x9, #{RUN_LENGTH}"));                // x10 = index past the run
    emitter.instruction("cmp x10, x1");                                         // does the run reach past the payload?
    emitter.instruction("csel x10, x10, x1, lt");                               // clip the last run
    emitter.instruction("add x11, x9, #1");                                     // x11 = index of the element being inserted
    emitter.label(&small_outer);
    emitter.instruction("cmp x11, x10");                                        // has every element of the run been inserted?
    emitter.instruction(&format!("b.ge {block_end}"));                          // the run is sorted
    emitter.instruction("ldr x13, [x0, x11, lsl #3]");                          // x13 = key to insert
    emitter.instruction("mov x12, x11");                                        // x12 = hole left by the key
    emitter.label(&small_inner);
    emitter.instruction("cmp x12, x9");                                         // did the hole reach the start of the run?
    emitter.instruction(&format!("b.le {small_insert}"));                       // nothing left to shift
    emitter.instruction("sub x15, x12, #1");                                    // x15 = slot left of the hole
    emitter.instruction("ldr x14, [x0, x15, lsl #3]");                          // x14 = element left of the hole
    emitter.instruction("cmp x14, x13");                                        // compare it with the key
    emitter.instruction(&format!("{in_place} {small_insert}"));                 // the key belongs in the hole
    emitter.instruction("str x14, [x0, x12, lsl #3]");                          // shift the element into the hole
    emitter.instruction("mov x12, x15");                                        // move the hole left
    emitter.instruction(&format!("b {small_inner}"));                           // check the next element
    emitter.label(&small_insert);
    emitter.instruction("str x13, [x0, x12, lsl #3]");                          // drop the key into the hole
    emitter.instruction("add x11, x11, #1");                                    // advance to the next element
    emitter.instruction(&format!("b {small_outer}"));                           // continue inserting
    emitter.label(&block_end);
    emitter.instruction("mov x9, x10");                                         // the next run starts where this one ended
    emitter.instruction(&format!("b {block_loop}"));                            // sort the next run
    emitter.label(&blocks_done);
    emitter.instruction(&format!("cmp x1, #{RUN_LENGTH}"));                     // is the whole payload a single run?
    emitter.instruction(&format!("b.gt {merge}"));                              // longer payloads merge their runs
    emitter.label(&done);
    emitter.instruction("ret");                                                 // the payload is sorted and nothing was allocated

    emitter.label(&merge);
    merge::emit_merge_aarch64(emitter, label, reverse);
}

/// Emits the x86_64 sort; the paths and their order are those of `emit_aarch64`. `rdi` holds
/// the array.
fn emit_x86_64(emitter: &mut Emitter, label: &str, reverse: bool) {
    let (out_of_order, against_reverse, in_place) =
        if reverse { ("jl", "jg", "jge") } else { ("jg", "jl", "jle") };
    let done = format!("{label}_done");
    let sorted_loop = format!("{label}_sorted_loop");
    let not_sorted = format!("{label}_not_sorted");
    let reversed_loop = format!("{label}_reversed_loop");
    let reverse_in_place = format!("{label}_reverse_in_place");
    let swap_loop = format!("{label}_swap_loop");
    let not_reversed = format!("{label}_not_reversed");
    let block_loop = format!("{label}_block_loop");
    let blocks_done = format!("{label}_blocks_done");
    let small_outer = format!("{label}_small_outer");
    let small_inner = format!("{label}_small_inner");
    let small_insert = format!("{label}_small_insert");
    let block_end = format!("{label}_block_end");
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

    // -- insertion sort each run of the payload in place --
    emitter.instruction("xor r9d, r9d");                                        // r9 = first index of the run
    emitter.label(&block_loop);
    emitter.instruction("cmp r9, rsi");                                         // has every run been sorted?
    emitter.instruction(&format!("jge {blocks_done}"));                         // all runs are sorted
    emitter.instruction(&format!("lea r10, [r9 + {RUN_LENGTH}]"));              // r10 = index past the run
    emitter.instruction("cmp r10, rsi");                                        // does the run reach past the payload?
    emitter.instruction("cmovg r10, rsi");                                      // clip the last run
    emitter.instruction("lea rcx, [r9 + 1]");                                   // rcx = index of the element being inserted
    emitter.label(&small_outer);
    emitter.instruction("cmp rcx, r10");                                        // has every element of the run been inserted?
    emitter.instruction(&format!("jge {block_end}"));                           // the run is sorted
    emitter.instruction("mov rax, QWORD PTR [rdi + rcx * 8]");                  // rax = key to insert
    emitter.instruction("mov rdx, rcx");                                        // rdx = hole left by the key
    emitter.label(&small_inner);
    emitter.instruction("cmp rdx, r9");                                         // did the hole reach the start of the run?
    emitter.instruction(&format!("jle {small_insert}"));                        // nothing left to shift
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
    emitter.label(&block_end);
    emitter.instruction("mov r9, r10");                                         // the next run starts where this one ended
    emitter.instruction(&format!("jmp {block_loop}"));                          // sort the next run
    emitter.label(&blocks_done);
    emitter.instruction(&format!("cmp rsi, {RUN_LENGTH}"));                     // is the whole payload a single run?
    emitter.instruction(&format!("jg {merge}"));                                // longer payloads merge their runs
    emitter.label(&done);
    emitter.instruction("ret");                                                 // the payload is sorted and nothing was allocated

    emitter.label(&merge);
    merge::emit_merge_x86_64(emitter, label, reverse);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// On every target both integer sorts keep their allocation-free paths ahead of the only
    /// allocation, and compare the slots themselves: neither calls a comparison thunk nor the
    /// thunk-driven `__rt_merge_sort`.
    #[test]
    fn integer_sorts_merge_inline_after_the_allocation_free_paths_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            for (reverse, label) in [(false, "__rt_sort_int"), (true, "__rt_rsort_int")] {
                let mut emitter = Emitter::new(target);
                emit_sort_int(&mut emitter, reverse);
                let asm = emitter.output();
                assert!(!asm.contains("__rt_merge_sort"), "{name} {label}: {asm}");
                assert!(!asm.contains("__rt_msort_cmp"), "{name} {label}: {asm}");
                let lines: Vec<&str> = asm.lines().map(str::trim).collect();
                let position = |needle: &str| {
                    lines
                        .iter()
                        .position(|line| line.starts_with(needle))
                        .unwrap_or_else(|| panic!("{name} {label}: no `{needle}` in\n{asm}"))
                };
                let allocation = position(&match target.arch {
                    Arch::AArch64 => format!("bl {}", target.extern_symbol("malloc")),
                    Arch::X86_64 => format!("call {}", target.extern_symbol("malloc")),
                });
                for path in ["_sorted_loop:", "_swap_loop:", "_small_outer:", "_done:"] {
                    assert!(position(&format!("{label}{path}")) < allocation, "{name}: {label}{path}");
                }
                let single_run = match target.arch {
                    Arch::AArch64 => format!("cmp x1, #{RUN_LENGTH}"),
                    Arch::X86_64 => format!("cmp rsi, {RUN_LENGTH}"),
                };
                assert!(position(&single_run) < allocation, "{name} {label}");
                // The merge loop itself calls nothing: its comparisons are inline.
                let start = position(&format!("{label}_merge_loop:"));
                let end = position(&format!("{label}_drain_left:"));
                assert!(
                    lines[start..end].iter().all(|line| !line.starts_with("bl") && !line.starts_with("call")),
                    "{name} {label}: the merge loop calls out"
                );
            }
        }
    }
}
