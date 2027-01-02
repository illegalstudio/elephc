//! Purpose:
//! Raises PHP's catchable `Error`s for comparisons that cannot finish — one that nests deeper
//! than the native stack allows, and one that re-enters an object it is already comparing —
//! and emits the checks the recursive comparison helpers run to detect both.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::compare`.
//! - `__rt_mixed_loose_eq_common` and `__rt_array_strict_eq`, at the top of every nested level.
//! - `__rt_obj_loose_eq`, around its property walk.
//!
//! Key details:
//! - PHP 8.3+ answers a `==` or `===` that runs out of stack with
//!   `Error: Maximum call stack size reached during comparison`, and a `==` over a cyclic object
//!   graph with `Error: Nesting level too deep - recursive dependency?`.
//! - The stack check fires a margin above `_stack_limit`, so the comparison's own `Error` wins
//!   over the generic call-stack fatal a guarded frame deeper in the same level would raise.
//! - Cycles are found without marking objects, because a throw abandons frames and could not
//!   clear a mark: one "tortoise" object from the current path is remembered and re-seeded each
//!   time the depth doubles (Brent's scheme). A cycle of any length meets it after at most twice
//!   its own depth. The frame that seeded the tortoise forgets it on the way out, and every
//!   top-level comparison starts with none, so a stale tortoise never outlives its path.
//! - Both entries are called from inside a comparison frame and never return: the frames above
//!   them are abandoned by the unwinder, whose owner guards release the cells those frames hold.

use crate::codegen_support::runtime::data::{COMPARE_CYCLE_ERROR_MSG, COMPARE_STACK_ERROR_MSG};
use crate::codegen_support::runtime::STACK_LIMIT_SYMBOL;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch, sentinels};

/// Left object remembered from the current comparison path, or zero.
pub(crate) const GUARD_OBJECT_SYMBOL: &str = "_cmp_guard_obj";

/// Recursion depth at which the remembered object was seeded.
pub(super) const GUARD_DEPTH_SYMBOL: &str = "_cmp_guard_depth";

/// Distance above `_stack_limit` at which a comparison level raises its `Error`.
///
/// One level also runs element readers, releases, and for objects a compiled comparison
/// adapter whose prologue is guarded at `_stack_limit` itself; 16 KiB keeps all of them above
/// the floor, so the comparison `Error` is the one PHP code observes.
const STACK_MARGIN_BYTES: i64 = 16 * 1024;

/// Emits the entry check of one recursive comparison level.
///
/// Calls `__rt_compare_stack_error` when the stack pointer is within the margin of the
/// published floor. When no floor was published (`_stack_limit` is zero) the check cannot
/// fire, so `unknown_floor_label`, when given, is branched to instead and lets the caller fall
/// back to a fixed depth cap. Clobbers x9 on AArch64 and r10 on x86_64 only.
pub(in crate::codegen_support::runtime) fn emit_stack_check(
    emitter: &mut Emitter,
    ok_label: &str,
    unknown_floor_label: Option<&str>,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", STACK_LIMIT_SYMBOL, 0);
            match unknown_floor_label {
                Some(unknown) => emitter.instruction(&format!("cbz x9, {unknown}")), // no published floor: the caller applies its depth cap
                None => emitter.instruction(&format!("cbz x9, {ok_label}")),    // no published floor: nothing to measure against
            }
            emitter.instruction(&format!("add x9, x9, #{}, lsl #12", STACK_MARGIN_BYTES >> 12)); // floor plus the comparison margin
            emitter.instruction("cmp sp, x9");                                  // is this comparison level still clear of the stack floor?
            emitter.instruction(&format!("b.hs {ok_label}"));                   // yes — compare this level
            emitter.instruction("bl __rt_compare_stack_error");                 // no — raise PHP's comparison call-stack Error (does not return)
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", STACK_LIMIT_SYMBOL, 0);
            emitter.instruction("test r10, r10");                               // was a stack floor published for this context?
            match unknown_floor_label {
                Some(unknown) => emitter.instruction(&format!("jz {unknown}")), // no published floor: the caller applies its depth cap
                None => emitter.instruction(&format!("jz {ok_label}")),         // no published floor: nothing to measure against
            }
            emitter.instruction(&format!("add r10, {STACK_MARGIN_BYTES}"));     // floor plus the comparison margin
            emitter.instruction("cmp rsp, r10");                                // is this comparison level still clear of the stack floor?
            emitter.instruction(&format!("jae {ok_label}"));                    // yes — compare this level
            emitter.instruction("call __rt_compare_stack_error");               // no — raise PHP's comparison call-stack Error (does not return)
        }
    }
}

/// Emits the reset that starts a top-level comparison with no remembered object.
///
/// `depth_reg` holds the recursion depth; only depth zero resets. Clobbers the symbol
/// scratch register only.
pub(in crate::codegen_support::runtime) fn emit_guard_reset_at_top_level(
    emitter: &mut Emitter,
    depth_reg: &str,
    skip_label: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("cbnz {depth_reg}, {skip_label}")), // nested levels keep the path's remembered object
        Arch::X86_64 => {
            emitter.instruction(&format!("test {depth_reg}, {depth_reg}"));     // is this the outermost comparison level?
            emitter.instruction(&format!("jnz {skip_label}"));                  // nested levels keep the path's remembered object
        }
    }
    abi::emit_store_zero_to_symbol(emitter, GUARD_OBJECT_SYMBOL, 0);
    emitter.label(skip_label);
}

/// Emits the cycle test an object level runs before walking its properties.
///
/// `left_reg` is the left object and `depth_reg` the recursion depth; both are preserved.
/// Calls `__rt_compare_cycle_error` when the left object is the remembered one. Otherwise,
/// when nothing is remembered or the depth has doubled since the last seed, remembers this
/// object and records that in `owner_slot` so the same frame can forget it on exit.
pub(in crate::codegen_support::runtime) fn emit_guard_enter(
    emitter: &mut Emitter,
    left_reg: &str,
    depth_reg: &str,
    owner_slot: &str,
    prefix: &str,
) {
    let seed = format!("{prefix}_guard_seed");
    let ready = format!("{prefix}_guard_ready");
    let cycle = format!("{prefix}_guard_cycle");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x10", GUARD_OBJECT_SYMBOL, 0);
            emitter.instruction(&format!("cmp x10, {left_reg}"));               // is this object already being compared further up this path?
            emitter.instruction(&format!("b.eq {cycle}"));                      // yes — the graph is cyclic
            emitter.instruction(&format!("cbz x10, {seed}"));                   // nothing remembered yet: remember this object
            abi::emit_load_symbol_to_reg(emitter, "x10", GUARD_DEPTH_SYMBOL, 0);
            emitter.instruction(&format!("cmp {depth_reg}, x10, lsl #1"));      // has the depth doubled since the remembered object was seeded?
            emitter.instruction(&format!("b.lo {ready}"));                      // not yet: keep the remembered object
            emitter.label(&seed);
            abi::emit_store_reg_to_symbol(emitter, left_reg, GUARD_OBJECT_SYMBOL, 0);
            abi::emit_store_reg_to_symbol(emitter, depth_reg, GUARD_DEPTH_SYMBOL, 0);
            emitter.instruction("mov x10, #1");                                 // this frame seeded the remembered object
            emitter.instruction(&format!("str x10, {owner_slot}"));             // forget it again when this frame returns
            emitter.instruction(&format!("b {ready}"));                         // continue with the property walk
            emitter.label(&cycle);
            emitter.instruction("bl __rt_compare_cycle_error");                 // raise PHP's nesting-level Error (does not return)
            emitter.label(&ready);
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", GUARD_OBJECT_SYMBOL, 0);
            emitter.instruction(&format!("cmp r10, {left_reg}"));               // is this object already being compared further up this path?
            emitter.instruction(&format!("je {cycle}"));                        // yes — the graph is cyclic
            emitter.instruction("test r10, r10");                               // is any object remembered for this path?
            emitter.instruction(&format!("jz {seed}"));                         // nothing remembered yet: remember this object
            abi::emit_load_symbol_to_reg(emitter, "r10", GUARD_DEPTH_SYMBOL, 0);
            emitter.instruction("add r10, r10");                                // twice the depth of the last seed
            emitter.instruction(&format!("cmp {depth_reg}, r10"));              // has the depth doubled since the remembered object was seeded?
            emitter.instruction(&format!("jb {ready}"));                        // not yet: keep the remembered object
            emitter.label(&seed);
            abi::emit_store_reg_to_symbol(emitter, left_reg, GUARD_OBJECT_SYMBOL, 0);
            abi::emit_store_reg_to_symbol(emitter, depth_reg, GUARD_DEPTH_SYMBOL, 0);
            emitter.instruction(&format!("mov {owner_slot}, 1"));               // this frame seeded the remembered object; forget it on return
            emitter.instruction(&format!("jmp {ready}"));                       // continue with the property walk
            emitter.label(&cycle);
            emitter.instruction("call __rt_compare_cycle_error");               // raise PHP's nesting-level Error (does not return)
            emitter.label(&ready);
        }
    }
}

/// Emits the exit half of the cycle test: the frame that seeded the remembered object
/// forgets it, unless a deeper frame has replaced it since. Preserves the result register.
pub(in crate::codegen_support::runtime) fn emit_guard_leave(
    emitter: &mut Emitter,
    owner_slot: &str,
    left_slot: &str,
    prefix: &str,
) {
    let skip = format!("{prefix}_guard_left");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x10, {owner_slot}"));             // did this frame seed the remembered object?
            emitter.instruction(&format!("cbz x10, {skip}"));                   // no: leave the path's state alone
            abi::emit_load_symbol_to_reg(emitter, "x10", GUARD_OBJECT_SYMBOL, 0);
            emitter.instruction(&format!("ldr x11, {left_slot}"));              // this frame's left object
            emitter.instruction("cmp x10, x11");                                // is it still the remembered one?
            emitter.instruction(&format!("b.ne {skip}"));                       // a deeper frame replaced it and already forgot its own
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {owner_slot}, 0"));               // did this frame seed the remembered object?
            emitter.instruction(&format!("je {skip}"));                         // no: leave the path's state alone
            abi::emit_load_symbol_to_reg(emitter, "r10", GUARD_OBJECT_SYMBOL, 0);
            emitter.instruction(&format!("cmp r10, {left_slot}"));              // is this frame's left object still the remembered one?
            emitter.instruction(&format!("jne {skip}"));                        // a deeper frame replaced it and already forgot its own
        }
    }
    abi::emit_store_zero_to_symbol(emitter, GUARD_OBJECT_SYMBOL, 0);
    emitter.label(&skip);
}

/// Emits `__rt_compare_stack_error` and `__rt_compare_cycle_error`.
pub fn emit_compare_stack_error(emitter: &mut Emitter) {
    emit_error(emitter, "__rt_compare_stack_error", "_compare_stack_err_msg", COMPARE_STACK_ERROR_MSG.len());
    emit_error(emitter, "__rt_compare_cycle_error", "_compare_cycle_err_msg", COMPARE_CYCLE_ERROR_MSG.len());
}

/// Emits one non-returning entry that constructs the standard `Error` with the message at
/// `message_symbol` and enters the unwinder.
fn emit_error(emitter: &mut Emitter, label: &str, message_symbol: &str, len: usize) {
    let arm = emitter.target.arch == Arch::AArch64;
    let object = if arm { "x0" } else { "rax" };
    let scratch = if arm { "x9" } else { "r10" };
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", label.trim_start_matches("__rt_")));
    emitter.label_global(label);
    emitter.instruction(if arm { "stp x29, x30, [sp, #-16]!" } else { "sub rsp, 8" }); // keep linkage on AArch64 and realign the SysV stack after the entering call
    emitter.instruction(if arm { "mov x0, #56" } else { "mov eax, 56" });       // request the compact Throwable payload
    abi::emit_call_label(emitter, "__rt_heap_alloc");
    if arm {
        emitter.instruction("mov x9, #6");                                      // stamp a runtime object owner
        emitter.instruction("str x9, [x0, #-8]");                               // publish the heap kind before acquiring an object handle
    } else {
        abi::emit_load_int_immediate(emitter, "r10", sentinels::x86_64_heap_kind_word(6) as i64);
        emitter.instruction("mov QWORD PTR [rax - 8], r10");                    // publish the canonical object heap kind
    }
    abi::emit_call_label(emitter, "__rt_object_handle_acquire");
    abi::emit_load_symbol_to_reg(emitter, scratch, "_spl_error_class_id", 0);
    emitter.instruction(if arm { "str x9, [x0]" } else { "mov QWORD PTR [rax], r10" }); // identify the catchable PHP Error class
    abi::emit_symbol_address(emitter, scratch, message_symbol);
    emitter.instruction(if arm { "str x9, [x0, #8]" } else { "mov QWORD PTR [rax + 8], r10" }); // borrow the immutable diagnostic text
    if arm {
        emitter.instruction(&format!("mov x9, #{len}"));                        // preserve the exact PHP diagnostic length
        emitter.instruction("str x9, [x0, #16]");                               // publish message length beside its pointer
        emitter.instruction("str xzr, [x0, #24]");                              // default the exception code to zero
        emitter.instruction("str xzr, [x0, #40]");                              // initialize the previous exception to null
    } else {
        emitter.instruction(&format!("mov QWORD PTR [rax + 16], {len}"));       // publish the exact PHP diagnostic length
        emitter.instruction("mov QWORD PTR [rax + 24], 0");                     // default the exception code to zero
        emitter.instruction("mov QWORD PTR [rax + 40], 0");                     // initialize the previous exception to null
    }
    sentinels::emit_throwable_creation_line_unknown(emitter, object);
    abi::emit_store_reg_to_symbol(emitter, object, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(emitter, GUARD_OBJECT_SYMBOL, 0);
    if arm {
        emitter.instruction("ldp x29, x30, [sp], #16");                         // retire local linkage before entering the unwinder
    }
    abi::emit_jump(emitter, "__rt_throw_current");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Target names every emitter in this file must support.
    const TARGETS: [&str; 5] = ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

    /// Emits with `emit` for `name` and returns the assembly text.
    fn asm_for(name: &str, pic: bool, emit: impl FnOnce(&mut Emitter)) -> String {
        let mut emitter = Emitter::new(Target::parse(name).unwrap());
        emitter.pic_data_refs = pic;
        emit(&mut emitter);
        emitter.output()
    }

    /// Every supported target builds PHP's `Error` with each comparison message and unwinds.
    #[test]
    fn comparison_errors_throw_the_php_error_on_every_target() {
        for name in TARGETS {
            for pic in [false, true] {
                let asm = asm_for(name, pic, emit_compare_stack_error);
                for (label, message) in [
                    ("__rt_compare_stack_error:", "_compare_stack_err_msg"),
                    ("__rt_compare_cycle_error:", "_compare_cycle_err_msg"),
                ] {
                    let body = &asm[asm.find(label).unwrap_or_else(|| panic!("{name}: {label}"))..];
                    let class = body.find("_spl_error_class_id").unwrap();
                    let text = body.find(message).unwrap();
                    let throw = body.find("__rt_throw_current").unwrap();
                    assert!(class < text && text < throw, "{name}, pic={pic}\n{body}");
                }
            }
        }
    }

    /// The entry check offers the unknown-floor escape before it measures against the limit.
    #[test]
    fn stack_check_tests_for_an_unknown_floor_before_comparing() {
        for name in TARGETS {
            let asm = asm_for(name, false, |e| emit_stack_check(e, "L_level_ok", Some("L_depth_cap")));
            let unknown = asm.find("L_depth_cap").unwrap();
            let ok = asm.find("L_level_ok").unwrap();
            let raise = asm.find("__rt_compare_stack_error").unwrap();
            assert!(unknown < ok && ok < raise, "{name}\n{asm}");
        }
    }

    /// An object level tests for the remembered object before it may replace it, and the
    /// leaving frame only forgets an object it still owns.
    #[test]
    fn cycle_guard_tests_before_seeding_and_forgets_only_its_own() {
        for name in TARGETS {
            let arm = name != "linux-x86_64";
            let (left, depth, owner, slot) = if arm {
                ("x0", "x2", "[sp, #64]", "[sp, #0]")
            } else {
                ("rdi", "rdx", "QWORD PTR [rbp - 72]", "QWORD PTR [rbp - 8]")
            };
            let enter = asm_for(name, false, |e| emit_guard_enter(e, left, depth, owner, "L_t"));
            let cycle_branch = enter.find("L_t_guard_cycle").unwrap();
            let seed = enter.find("L_t_guard_seed:").unwrap();
            assert!(cycle_branch < seed, "{name}\n{enter}");
            assert!(enter.contains("__rt_compare_cycle_error"), "{name}\n{enter}");
            let leave = asm_for(name, false, |e| emit_guard_leave(e, owner, slot, "L_t"));
            assert!(leave.matches("L_t_guard_left").count() >= 3, "{name}\n{leave}");
            assert!(leave.contains(GUARD_OBJECT_SYMBOL), "{name}\n{leave}");
        }
    }
}
