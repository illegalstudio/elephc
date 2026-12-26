//! Purpose:
//! Describes the two structural walks PHP runs over arrays and objects: `==`, and the ordering
//! behind `<`, `>` and `<=>`. Both visit the same entries, so the walkers share one emitter.
//!
//! Called from:
//! - `super::array_loose_eq` and `super::obj_loose_eq`, which emit each walk once.
//! - `super::php_compare`, which reads the ordering codes.
//!
//! Key details:
//! - An equality walk answers 1 (equal) or 0. An ordering walk answers -1, 0 or 1, or
//!   `UNCOMPARABLE` when a key is missing on one side or an entry pair is not comparable. PHP
//!   reports that pair as 1 for `<=>` and as false for every relational operator.
//! - `__rt_mixed_order_d` orders one pair of boxed entries at a given recursion depth.

use super::MAX_LOOSE_EQ_DEPTH;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Ordering code of two values PHP cannot compare.
pub(super) const UNCOMPARABLE: i64 = 2;

/// The question a structural walk answers.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Walk {
    Equality,
    Ordering,
}

impl Walk {
    /// Returns the global symbol of the array walker.
    pub(super) fn array_symbol(self) -> &'static str {
        match self {
            Walk::Equality => "__rt_mixed_array_loose_eq",
            Walk::Ordering => "__rt_mixed_array_order",
        }
    }

    /// Returns the local label prefix of the array walker.
    pub(super) fn array_prefix(self) -> &'static str {
        match self {
            Walk::Equality => "__rt_male",
            Walk::Ordering => "__rt_mao",
        }
    }

    /// Returns the global symbol of the object walker.
    pub(super) fn object_symbol(self) -> &'static str {
        match self {
            Walk::Equality => "__rt_obj_loose_eq",
            Walk::Ordering => "__rt_obj_order",
        }
    }

    /// Returns the local label prefix of the object walker.
    pub(super) fn object_prefix(self) -> &'static str {
        match self {
            Walk::Equality => "__rt_ole",
            Walk::Ordering => "__rt_oor",
        }
    }

    /// Returns the helper that compares two boxed entries at the current depth.
    pub(super) fn value_symbol(self) -> &'static str {
        match self {
            Walk::Equality => "__rt_mixed_loose_eq_d",
            Walk::Ordering => "__rt_mixed_order_d",
        }
    }

    /// Ends the walk when the entry result in the integer result register is not "equal".
    pub(super) fn emit_leave_on_difference(self, emitter: &mut Emitter, prefix: &str) {
        // -- leave the walk on the first differing entry --
        match (emitter.target.arch, self) {
            (Arch::AArch64, Walk::Equality) => {
                emitter.instruction(&format!("cbz x0, {prefix}_false"));        // one differing entry ends the comparison
            }
            (Arch::AArch64, Walk::Ordering) => {
                emitter.instruction(&format!("cbnz x0, {prefix}_done"));        // the first entry that differs decides the order
            }
            (Arch::X86_64, Walk::Equality) => {
                emitter.instruction("test rax, rax");                           // did the two entries compare equal?
                emitter.instruction(&format!("jz {prefix}_false"));             // one differing entry ends the comparison
            }
            (Arch::X86_64, Walk::Ordering) => {
                emitter.instruction("test rax, rax");                           // did the two entries compare equal?
                emitter.instruction(&format!("jnz {prefix}_done"));             // the first entry that differs decides the order
            }
        }
    }

    /// Emits the walk's results: `_true` (all entries equal), `_sizes` (entered with the flags of
    /// left count against right count) and `_false` (they differ, or are not comparable).
    ///
    /// Control continues at the caller's `_done` label with the result in place.
    pub(super) fn emit_results(self, emitter: &mut Emitter, prefix: &str) {
        let result = abi::int_result_reg(emitter);
        let (equal, different) = match self {
            Walk::Equality => (1, 0),
            Walk::Ordering => (0, UNCOMPARABLE),
        };
        let done = format!("{prefix}_done");
        // -- materialize the walk result --
        emitter.label(&format!("{prefix}_true"));
        abi::emit_load_int_immediate(emitter, result, equal);
        abi::emit_jump(emitter, &done);
        emitter.label(&format!("{prefix}_sizes"));
        if self == Walk::Ordering {
            match emitter.target.arch {
                Arch::AArch64 => {
                    // -- turn the entry counts into -1 or 1 --
                    emitter.instruction("cset x0, hi");                         // 1 when the left side holds more entries
                    emitter.instruction("csinv x0, x0, xzr, hi");               // otherwise it holds fewer and sorts first as -1
                }
                Arch::X86_64 => {
                    // -- turn the entry counts into -1 or 1 --
                    emitter.instruction("seta al");                             // 1 when the left side holds more entries
                    emitter.instruction("movzx eax, al");                       // widen the predicate byte
                    emitter.instruction("lea rax, [rax + rax - 1]");            // map more to 1 and fewer to -1
                }
            }
            abi::emit_jump(emitter, &done);
        }
        emitter.label(&format!("{prefix}_false"));
        abi::emit_load_int_immediate(emitter, result, different);
    }
}

/// Emits `__rt_mixed_order_d`: AArch64 `x0`/`x1`/`x2` / x86_64 `rdi`/`rsi`/`rdx` = two borrowed
/// boxed cells and the recursion depth; returns an ordering code in `x0` / `rax`.
pub fn emit_mixed_order(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_order_d ---");
    emitter.label_global("__rt_mixed_order_d");
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- set up the entry comparison frame --
            emitter.instruction("sub sp, sp, #64");                             // reserve both cells, the depth and the left triple
            emitter.instruction("stp x29, x30, [sp, #48]");                     // save frame pointer and return address
            emitter.instruction("add x29, sp, #48");                            // establish the entry comparison frame pointer
            emitter.instruction("stp x0, x1, [sp]");                            // keep both boxed entries
            emitter.instruction("str x2, [sp, #16]");                           // keep the recursion depth
            // -- stop before the native stack or the depth cap runs out --
            super::stack_error::emit_stack_check(emitter, "__rt_mord_level_ok", Some("__rt_mord_depth_cap"));
            emitter.label("__rt_mord_depth_cap");
            emitter.instruction("ldr x2, [sp, #16]");                           // reload the depth for the fallback cap
            abi::emit_load_int_immediate(emitter, "x9", MAX_LOOSE_EQ_DEPTH);
            emitter.instruction("cmp x2, x9");                                  // is this level past the fallback cap?
            emitter.instruction("b.ge __rt_mord_uncomparable");                 // stop instead of recursing into a cycle forever
            // -- unbox both entries into two value triples --
            emitter.label("__rt_mord_level_ok");
            emitter.instruction("ldr x0, [sp]");                                // reload the left entry
            abi::emit_call_label(emitter, "__rt_mixed_unbox"); // left cell -> x0=tag, x1=lo, x2=hi
            emitter.instruction("stp x0, x1, [sp, #24]");                       // save the left tag and low payload word
            emitter.instruction("str x2, [sp, #40]");                           // save the left high payload word
            emitter.instruction("ldr x0, [sp, #8]");                            // reload the right entry
            abi::emit_call_label(emitter, "__rt_mixed_unbox"); // right cell -> x0=tag, x1=lo, x2=hi
            emitter.instruction("mov x3, x0");                                  // pass the right tag
            emitter.instruction("mov x4, x1");                                  // pass the right low payload word
            emitter.instruction("mov x5, x2");                                  // pass the right high payload word
            emitter.instruction("ldp x0, x1, [sp, #24]");                       // pass the left tag and low payload word
            emitter.instruction("ldr x2, [sp, #40]");                           // pass the left high payload word
            emitter.instruction("ldr x6, [sp, #16]");                           // pass the recursion depth
            // -- order the two values one level down --
            abi::emit_call_label(emitter, "__rt_php_compare_d"); // x0 = ordering, x1 = not comparable
            emitter.instruction("cbz x1, __rt_mord_done");                      // an ordered pair returns its ordering
            emitter.label("__rt_mord_uncomparable");
            abi::emit_load_int_immediate(emitter, "x0", UNCOMPARABLE);
            // -- release the frame and return the ordering code --
            emitter.label("__rt_mord_done");
            // -- restore the frame and return --
            emitter.instruction("ldp x29, x30, [sp, #48]");                     // restore frame pointer and return address
            emitter.instruction("add sp, sp, #64");                             // release the entry comparison frame
            emitter.instruction("ret");                                         // return the ordering code
        }
        Arch::X86_64 => {
            // -- set up the entry comparison frame --
            emitter.instruction("push rbp");                                    // save the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the entry comparison frame pointer
            emitter.instruction("sub rsp, 48");                                 // reserve both cells, the depth and the left triple
            emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                // keep the left boxed entry
            emitter.instruction("mov QWORD PTR [rbp - 16], rsi");               // keep the right boxed entry
            emitter.instruction("mov QWORD PTR [rbp - 24], rdx");               // keep the recursion depth
            // -- stop before the native stack or the depth cap runs out --
            super::stack_error::emit_stack_check(emitter, "__rt_mord_level_ok", Some("__rt_mord_depth_cap"));
            emitter.label("__rt_mord_depth_cap");
            abi::emit_load_int_immediate(emitter, "r10", MAX_LOOSE_EQ_DEPTH);
            emitter.instruction("cmp QWORD PTR [rbp - 24], r10");               // is this level past the fallback cap?
            emitter.instruction("jge __rt_mord_uncomparable");                  // stop instead of recursing into a cycle forever
            // -- unbox both entries into two value triples --
            emitter.label("__rt_mord_level_ok");
            emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                // reload the left entry
            abi::emit_call_label(emitter, "__rt_mixed_unbox"); // left cell -> rax=tag, rdi=lo, rdx=hi
            emitter.instruction("mov QWORD PTR [rbp - 32], rax");               // save the left tag
            emitter.instruction("mov QWORD PTR [rbp - 40], rdi");               // save the left low payload word
            emitter.instruction("mov QWORD PTR [rbp - 48], rdx");               // save the left high payload word
            emitter.instruction("mov rax, QWORD PTR [rbp - 16]");               // reload the right entry
            abi::emit_call_label(emitter, "__rt_mixed_unbox"); // right cell -> rax=tag, rdi=lo, rdx=hi
            emitter.instruction("mov rcx, rax");                                // pass the right tag
            emitter.instruction("mov r8, rdi");                                 // pass the right low payload word
            emitter.instruction("mov r9, rdx");                                 // pass the right high payload word
            emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");               // pass the left tag
            emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");               // pass the left low payload word
            emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");               // pass the left high payload word
            emitter.instruction("mov r10, QWORD PTR [rbp - 24]");               // pass the recursion depth
            // -- order the two values one level down --
            abi::emit_call_label(emitter, "__rt_php_compare_d"); // rax = ordering, rdx = not comparable
            emitter.instruction("test rdx, rdx");                               // could PHP order the pair?
            emitter.instruction("jz __rt_mord_done");                           // an ordered pair returns its ordering
            emitter.label("__rt_mord_uncomparable");
            abi::emit_load_int_immediate(emitter, "rax", UNCOMPARABLE);
            // -- release the frame and return the ordering code --
            emitter.label("__rt_mord_done");
            // -- restore the frame and return --
            emitter.instruction("leave");                                       // release the entry comparison frame
            emitter.instruction("ret");                                         // return the ordering code
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{array_loose_eq, obj_loose_eq, php_compare};
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};
    use std::collections::HashSet;

    /// Emits both walks and the comparison they recurse into for one target.
    fn emit(target: Target) -> String {
        let mut emitter = Emitter::new(target);
        php_compare::emit_php_compare(&mut emitter);
        array_loose_eq::emit_mixed_array_walks(&mut emitter);
        obj_loose_eq::emit_obj_walks(&mut emitter, true);
        emit_mixed_order(&mut emitter);
        emitter.output()
    }

    /// Verifies every target defines both walks and that no branch leaves for a missing label.
    #[test]
    fn walks_define_every_label_they_reach_on_both_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit(target);
            let mut defined = HashSet::new();
            for line in asm.lines() {
                if let Some(label) = line.strip_suffix(':') {
                    assert!(defined.insert(label), "duplicate {label} for {target:?}");
                }
            }
            for walk in [Walk::Equality, Walk::Ordering] {
                assert!(defined.contains(walk.array_symbol()), "{target:?}");
                assert!(defined.contains(walk.object_symbol()), "{target:?}");
                for prefix in [walk.array_prefix(), walk.object_prefix()] {
                    let local = format!("{prefix}_");
                    for word in asm.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                        assert!(!word.starts_with(&local) || defined.contains(word), "{word} for {target:?}");
                    }
                }
            }
            for word in asm.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                assert!(!word.starts_with("__rt_pcmp_") || defined.contains(word), "{word} for {target:?}");
            }
        }
    }
}
