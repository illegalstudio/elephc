//! Purpose:
//! Emits the runtime half of the call-stack overflow guard: `__rt_stack_limit_init`
//! measures the running stack and publishes the low-water address every compiled
//! function prologue compares against, and `__rt_stack_overflow` is the controlled
//! fatal reached when a prologue finds the stack pointer below that address.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - `_stack_limit` is the *current* execution context's floor. It is zero-initialized,
//!   and a zero value disables the guard, so any program that never reaches the
//!   initializer behaves exactly as it did before the guard existed.
//! - `_stack_limit_main` remembers the OS-thread floor so `__rt_fiber_switch` can restore
//!   it when control leaves a coroutine stack; fiber stacks get their own floor derived
//!   from the fiber's mmap base.
//! - `__rt_stack_overflow` never returns normally and never needs a valid frame: prologues
//!   reach it with a plain branch, and cdylibs escape through the active host boundary.
//! - A standalone program reports and runs its shutdown phase on a fresh guarded stack, so a
//!   shutdown function that recurses meets the guard again instead of the reserve's end.

use crate::codegen_support::runtime::data::STACK_OVERFLOW_MSG;
use crate::codegen_support::runtime::exceptions::emit_runtime_fatal_call;
use crate::codegen_support::runtime::fibers::FIBER_GUARD_PAGE_SIZE;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Symbol holding the low-water stack address for the currently running context.
/// Zero means "guard disabled"; every prologue check is an unsigned compare against it.
pub(crate) const STACK_LIMIT_SYMBOL: &str = "_stack_limit";

/// Symbol holding the OS-thread (non-fiber) stack floor, used to restore
/// `_stack_limit` when a fiber switch returns to the main context.
pub(crate) const STACK_LIMIT_MAIN_SYMBOL: &str = "_stack_limit_main";

/// Bytes kept in reserve below the published limit.
///
/// The prologue check runs *after* the frame has been reserved, so this margin only has to
/// cover what a single guarded frame can still consume before the next guarded call:
/// outgoing stack-argument areas, `__rt_*` helper frames, and the libc calls those make.
/// 32 KiB is far above any of those, costs 0.4% of a default 8 MiB OS stack, and stays at
/// one eighth of the 256 KiB coroutine stack a Fiber or Generator body runs on — the one
/// place where an over-generous reserve would visibly cut the usable recursion depth.
pub(crate) const STACK_GUARD_RESERVE_BYTES: i64 = 32 * 1024;

/// `RLIMIT_STACK` resource number. Identical (3) on Linux and macOS.
const RLIMIT_STACK: i64 = 3;

/// Upper clamp on the measured stack budget.
///
/// `getrlimit` reports `RLIM_INFINITY` for an unlimited stack (`0xFFFF_FFFF_FFFF_FFFF` on
/// Linux, `0x7FFF_FFFF_FFFF_FFFF` on macOS). Clamping keeps the computed floor a real
/// address instead of wrapping below zero; the cost is that a genuinely unlimited stack
/// reports the fatal after 64 MiB instead of running until the OS refuses to grow it.
const STACK_BUDGET_CAP_BYTES: i64 = 64 * 1024 * 1024;

/// Budget used when `getrlimit` fails outright (8 MiB — the default on both platforms).
const STACK_BUDGET_FALLBACK_BYTES: i64 = 8 * 1024 * 1024;

/// Smallest budget worth guarding. Below this the reserve would swallow the whole stack,
/// so the guard is disabled instead of publishing a floor that is effectively at the
/// current stack pointer.
const STACK_BUDGET_MIN_BYTES: i64 = 256 * 1024;

/// Emits `__rt_stack_limit_init`, which measures the running OS stack once at process
/// start and publishes the resulting floor into `_stack_limit` and `_stack_limit_main`.
///
/// Takes no arguments and returns nothing. Clobbers the caller-saved registers a plain
/// `getrlimit(RLIMIT_STACK, &rlimit)` call clobbers, so callers must invoke it before any
/// live argument register matters (the `main` prologue calls it after argc/argv have been
/// stored to globals).
///
/// The published floor is `entry_sp - min(rlim_cur, 64 MiB) + 64 KiB`. When `getrlimit`
/// fails, the reported limit is implausibly small, or the subtraction would wrap, zero is
/// published instead and the guard stays inert for the whole process.
pub fn emit_stack_limit_init(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stack_limit_init (publish the call-stack floor) ---");
    emitter.label_global("__rt_stack_limit_init");
    match emitter.target.arch {
        Arch::AArch64 => emit_stack_limit_init_aarch64(emitter),
        Arch::X86_64 => emit_stack_limit_init_x86_64(emitter),
    }
}

/// AArch64 implementation of `__rt_stack_limit_init` (macOS and Linux share it).
///
/// Reserves a 32-byte frame: the low 16 bytes are the `struct rlimit` output buffer and
/// the high 16 bytes hold the saved x29/x30 pair. x29 doubles as the "stack top" reference
/// because it is callee-saved and therefore survives the `getrlimit` call unchanged.
fn emit_stack_limit_init_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #32");                                     // reserve the rlimit output buffer plus this helper's frame footer
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save the caller frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // anchor the frame pointer and remember it as the stack-top reference

    // -- getrlimit(RLIMIT_STACK, &rlimit) --
    emitter.instruction(&format!("mov x0, #{}", RLIMIT_STACK));                 // resource = RLIMIT_STACK
    emitter.instruction("mov x1, sp");                                          // destination = the 16-byte rlimit buffer at the bottom of this frame
    emitter.bl_c("getrlimit");                                                  // x0 = 0 on success, -1 on failure

    // -- pick the budget: rlim_cur on success, the platform default otherwise --
    abi::emit_load_int_immediate(emitter, "x1", STACK_BUDGET_FALLBACK_BYTES);
    emitter.instruction("cbnz x0, __rt_stack_limit_init_clamp");                // keep the fallback budget when getrlimit reported a failure
    emitter.instruction("ldr x1, [sp]");                                        // x1 = rlim_cur, the soft stack limit in bytes

    // -- clamp the budget into a range that yields a real address --
    emitter.label("__rt_stack_limit_init_clamp");
    abi::emit_load_int_immediate(emitter, "x2", STACK_BUDGET_CAP_BYTES);
    emitter.instruction("cmp x1, x2");                                          // is the reported budget above the cap (or RLIM_INFINITY)?
    emitter.instruction("csel x1, x1, x2, lo");                                 // x1 = min(budget, cap) using an unsigned comparison
    abi::emit_load_int_immediate(emitter, "x2", STACK_BUDGET_MIN_BYTES);
    emitter.instruction("cmp x1, x2");                                          // is the budget too small to be worth guarding?
    emitter.instruction("b.lo __rt_stack_limit_init_disable");                  // yes — leave the guard disabled rather than publish a bogus floor

    // -- floor = entry stack pointer - (budget - reserve) --
    abi::emit_load_int_immediate(emitter, "x2", STACK_GUARD_RESERVE_BYTES);
    emitter.instruction("sub x1, x1, x2");                                      // subtract the reserve kept for helper frames and the fatal path
    emitter.instruction("sub x0, x29, x1");                                     // x0 = the lowest stack address compiled prologues may reach
    emitter.instruction("cmp x0, x29");                                         // did the subtraction wrap below address zero?
    emitter.instruction("b.hs __rt_stack_limit_init_disable");                  // yes — an unusable floor, so disable the guard instead
    emitter.instruction("b __rt_stack_limit_init_store");                       // publish the computed floor

    // -- disabled: publish zero so every prologue compare passes --
    emitter.label("__rt_stack_limit_init_disable");
    emitter.instruction("mov x0, #0");                                          // zero disables the guard for the rest of the process

    emitter.label("__rt_stack_limit_init_store");
    abi::emit_store_reg_to_symbol(emitter, "x0", STACK_LIMIT_SYMBOL, 0);
    abi::emit_store_reg_to_symbol(emitter, "x0", STACK_LIMIT_MAIN_SYMBOL, 0);
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the caller frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the rlimit buffer and frame footer
    emitter.instruction("ret");                                                 // return to the process entry prologue
}

/// x86_64 (Linux) implementation of `__rt_stack_limit_init`.
///
/// Mirrors the AArch64 path with SysV registers. `rbp` is the stack-top reference because
/// it is callee-saved and therefore preserved across the `getrlimit` call; the 16 bytes
/// below it are the `struct rlimit` output buffer, which also keeps `rsp` 16-byte aligned
/// at the call site.
fn emit_stack_limit_init_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // anchor the frame pointer and remember it as the stack-top reference
    emitter.instruction("sub rsp, 16");                                         // reserve the 16-byte rlimit output buffer, keeping rsp 16-byte aligned

    // -- getrlimit(RLIMIT_STACK, &rlimit) --
    emitter.instruction(&format!("mov edi, {}", RLIMIT_STACK));                 // resource = RLIMIT_STACK
    emitter.instruction("mov rsi, rsp");                                        // destination = the 16-byte rlimit buffer below the frame pointer
    emitter.bl_c("getrlimit");                                                  // eax = 0 on success, -1 on failure

    // -- pick the budget: rlim_cur on success, the platform default otherwise --
    emitter.instruction(&format!("mov rcx, {}", STACK_BUDGET_FALLBACK_BYTES));  // preload the fallback budget without disturbing the result flags
    emitter.instruction("test eax, eax");                                       // did getrlimit succeed?
    emitter.instruction("jnz __rt_stack_limit_init_clamp");                     // keep the fallback budget when getrlimit reported a failure
    emitter.instruction("mov rcx, QWORD PTR [rsp]");                            // rcx = rlim_cur, the soft stack limit in bytes

    // -- clamp the budget into a range that yields a real address --
    emitter.label("__rt_stack_limit_init_clamp");
    emitter.instruction(&format!("mov rdx, {}", STACK_BUDGET_CAP_BYTES));       // materialize the budget cap for the clamp comparison
    emitter.instruction("cmp rcx, rdx");                                        // is the reported budget above the cap (or RLIM_INFINITY)?
    emitter.instruction("cmova rcx, rdx");                                      // rcx = min(budget, cap) using an unsigned comparison
    emitter.instruction(&format!("mov rdx, {}", STACK_BUDGET_MIN_BYTES));       // materialize the smallest budget worth guarding
    emitter.instruction("cmp rcx, rdx");                                        // is the budget too small to be worth guarding?
    emitter.instruction("jb __rt_stack_limit_init_disable");                    // yes — leave the guard disabled rather than publish a bogus floor

    // -- floor = entry stack pointer - (budget - reserve) --
    emitter.instruction(&format!("sub rcx, {}", STACK_GUARD_RESERVE_BYTES));    // subtract the reserve kept for helper frames and the fatal path
    emitter.instruction("mov rax, rbp");                                        // start from the remembered stack-top reference
    emitter.instruction("sub rax, rcx");                                        // rax = the lowest stack address compiled prologues may reach
    emitter.instruction("cmp rax, rbp");                                        // did the subtraction wrap below address zero?
    emitter.instruction("jae __rt_stack_limit_init_disable");                   // yes — an unusable floor, so disable the guard instead
    emitter.instruction("jmp __rt_stack_limit_init_store");                     // publish the computed floor

    // -- disabled: publish zero so every prologue compare passes --
    emitter.label("__rt_stack_limit_init_disable");
    emitter.instruction("xor eax, eax");                                        // zero disables the guard for the rest of the process

    emitter.label("__rt_stack_limit_init_store");
    abi::emit_store_reg_to_symbol(emitter, "rax", STACK_LIMIT_SYMBOL, 0);
    abi::emit_store_reg_to_symbol(emitter, "rax", STACK_LIMIT_MAIN_SYMBOL, 0);
    emitter.instruction("mov rsp, rbp");                                        // release the rlimit output buffer
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the process entry prologue
}

/// Usable bytes of the fresh stack the shutdown phase runs on after an overflow: the default
/// OS stack size, mapped lazily, so shutdown functions get the depth they would have had in php
/// (which unwinds the overflowing frames before running them).
const SHUTDOWN_STACK_BYTES: i64 = 8 * 1024 * 1024;

/// Symbol set once `__rt_stack_overflow` has moved onto its fresh shutdown stack, so an
/// overflow during the shutdown phase reports without mapping (and looping) again.
pub(crate) const STACK_OVERFLOW_SWITCHED_SYMBOL: &str = "_stack_overflow_switched";

/// Emits `__rt_stack_overflow`, the controlled fatal for call-stack exhaustion.
///
/// Reached by a plain branch (never a call) from a function prologue that found the stack
/// pointer below `_stack_limit`, so it must not assume a usable frame and never returns.
/// A standalone program first moves onto a fresh guarded stack (`__rt_fiber_alloc_stack`) and
/// publishes its floor as both the current and the main floor: the report, the output
/// handlers and the shutdown functions then run with a working guard, so a shutdown function
/// that recurses gets the clean fatal again instead of running off the 32 KiB reserve. A
/// second overflow, or a failed mapping, disables the guard and reports on the reserve; the
/// shutdown functions already running are not restarted. A cdylib keeps the host's stack (the
/// boundary escape restores it). Then it reports PHP's stack-overflow wording through the shared
/// runtime-fatal path and ends through `__rt_runtime_fatal_exit` (shutdown functions, 255).
pub fn emit_stack_overflow(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stack_overflow (controlled call-depth fatal) ---");
    emitter.label_global("__rt_stack_overflow");
    if emitter.phpext_output {
        // A PHP host receives the recoverable error after native cleanup, without a raw fatal line.
        abi::emit_cdylib_exit_escape(emitter);
    }
    align_stack(emitter);
    if emitter.cdylib_boundary {
        emit_cdylib_boundary_overflow(emitter);
    } else {
        emit_switch_to_shutdown_stack(emitter);
    }
    // -- no fresh stack: disable the guard, the report runs in the reserve below it --
    abi::emit_store_zero_to_symbol(emitter, STACK_LIMIT_SYMBOL, 0);
    emitter.label("__rt_stack_overflow_report");
    emit_runtime_fatal_call(emitter, "_stack_err_msg", STACK_OVERFLOW_MSG);
    abi::emit_cdylib_exit_escape(emitter);
    abi::emit_jump(emitter, "__rt_runtime_fatal_exit");
}

/// Inside an active cdylib host boundary the overflow is a recoverable runtime failure for the
/// host, not a PHP fatal: the wording goes to stderr only (the host owns stdout) and the
/// boundary escape unwinds to the host. With no active boundary it falls through to the
/// standalone report.
fn emit_cdylib_boundary_overflow(emitter: &mut Emitter) {
    let msg_len = STACK_OVERFLOW_MSG.len();
    let scratch = match emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r11",
    };
    abi::emit_load_symbol_to_reg(emitter, scratch, crate::codegen_support::cdylib::BOUNDARY_ACTIVE, 0);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cbz x9, __rt_stack_overflow_standalone");      // no active host boundary: report as a standalone fatal
            abi::emit_symbol_address(emitter, "x1", "_stack_err_msg");
            emitter.instruction(&format!("mov x2, #{}", msg_len));              // byte length of the call-stack overflow message
            emitter.instruction("mov x0, #2");                                  // write the diagnostic to stderr
            emitter.syscall(4);
        }
        Arch::X86_64 => {
            emitter.instruction("test r11, r11");                               // is a host boundary active?
            emitter.instruction("jz __rt_stack_overflow_standalone");           // no active host boundary: report as a standalone fatal
            abi::emit_symbol_address(emitter, "rsi", "_stack_err_msg");
            emitter.instruction(&format!("mov edx, {}", msg_len));              // byte length of the call-stack overflow message
            emitter.instruction("mov edi, 2");                                  // write the diagnostic to stderr
            emitter.instruction("mov eax, 1");                                  // Linux x86_64 syscall number 1 = write
            emitter.instruction("syscall");                                     // emit the call-stack overflow diagnostic
        }
    }
    abi::emit_cdylib_exit_escape(emitter);
    emitter.label("__rt_stack_overflow_standalone");
}

/// Rounds the stack pointer down to the 16-byte call alignment; the faulting prologue may not
/// have finished its frame, and this path never returns, so the old value is not kept.
fn align_stack(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x9, sp");                                  // the faulting prologue may not have finished aligning sp
            emitter.instruction("and x9, x9, #-16");                            // round down to the 16-byte call alignment
            emitter.instruction("mov sp, x9");                                  // this path never returns, so the caller's sp is not restored
        }
        Arch::X86_64 => {
            emitter.instruction("and rsp, -16");                                // align the stack for the report calls; this path never returns
        }
    }
}

/// Moves a first overflow onto a fresh mmap'd stack with its own floor and jumps to the
/// report; falls through (guard to be disabled) on a second overflow or a failed mapping.
fn emit_switch_to_shutdown_stack(emitter: &mut Emitter) {
    let floor_offset = i64::from(FIBER_GUARD_PAGE_SIZE) + STACK_GUARD_RESERVE_BYTES;
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.comment("-- a first overflow moves onto a fresh guarded stack --");
            abi::emit_load_symbol_to_reg(emitter, "x10", STACK_OVERFLOW_SWITCHED_SYMBOL, 0);
            emitter.instruction("cbnz x10, __rt_stack_overflow_reserve");       // an overflow during shutdown reports on the reserve
            emitter.instruction("mov x10, #1");                                 // mark the shutdown stack as taken
            abi::emit_store_reg_to_symbol(emitter, "x10", STACK_OVERFLOW_SWITCHED_SYMBOL, 0);
            abi::emit_load_int_immediate(emitter, "x0", SHUTDOWN_STACK_BYTES);
            emitter.instruction("bl __rt_fiber_alloc_stack");                   // x0 = mapping base, x1 = aligned stack top (0 on failure)
            emitter.instruction("cbz x0, __rt_stack_overflow_reserve");         // no mapping: report on the reserve without a guard
            abi::emit_load_int_immediate(emitter, "x9", floor_offset);
            emitter.instruction("add x0, x0, x9");                              // floor = base + guard page + the usual reserve
            emitter.instruction("mov x11, x0");                                 // keep the floor across the symbol stores
            abi::emit_store_reg_to_symbol(emitter, "x11", STACK_LIMIT_SYMBOL, 0);
            abi::emit_store_reg_to_symbol(emitter, "x11", STACK_LIMIT_MAIN_SYMBOL, 0);
            emitter.instruction("mov sp, x1");                                  // continue on the fresh stack; the overflowing frames are abandoned
            emitter.instruction("b __rt_stack_overflow_report");                // report and shut down with the guard live
        }
        Arch::X86_64 => {
            emitter.comment("-- a first overflow moves onto a fresh guarded stack --");
            abi::emit_load_symbol_to_reg(emitter, "r10", STACK_OVERFLOW_SWITCHED_SYMBOL, 0);
            emitter.instruction("test r10, r10");                               // has the shutdown stack already been taken?
            emitter.instruction("jnz __rt_stack_overflow_reserve");             // an overflow during shutdown reports on the reserve
            emitter.instruction("mov r10, 1");                                  // mark the shutdown stack as taken
            abi::emit_store_reg_to_symbol(emitter, "r10", STACK_OVERFLOW_SWITCHED_SYMBOL, 0);
            emitter.instruction(&format!("mov rdi, {SHUTDOWN_STACK_BYTES}"));   // requested usable size of the shutdown stack
            emitter.instruction("call __rt_fiber_alloc_stack");                 // rax = mapping base, rdx = aligned stack top (0 on failure)
            emitter.instruction("test rax, rax");                               // did the mapping fail?
            emitter.instruction("jz __rt_stack_overflow_reserve");              // no mapping: report on the reserve without a guard
            emitter.instruction(&format!("add rax, {floor_offset}"));           // floor = base + guard page + the usual reserve
            abi::emit_store_reg_to_symbol(emitter, "rax", STACK_LIMIT_SYMBOL, 0);
            abi::emit_store_reg_to_symbol(emitter, "rax", STACK_LIMIT_MAIN_SYMBOL, 0);
            emitter.instruction("mov rsp, rdx");                                // continue on the fresh stack; the overflowing frames are abandoned
            emitter.instruction("jmp __rt_stack_overflow_report");              // report and shut down with the guard live
        }
    }
    emitter.label("__rt_stack_overflow_reserve");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Every supported target must emit both guard helpers, and the initializer must reach
    /// `getrlimit` through the platform's C-symbol spelling rather than a hardcoded name.
    #[test]
    fn test_stack_guard_helpers_emit_for_every_supported_target() {
        for (target, getrlimit_call) in [
            (Target::new(Platform::MacOS, Arch::AArch64), "bl _getrlimit"),
            (Target::new(Platform::Linux, Arch::AArch64), "bl getrlimit"),
            (Target::new(Platform::Linux, Arch::X86_64), "call getrlimit"),
        ] {
            let mut emitter = Emitter::new(target);
            emit_stack_limit_init(&mut emitter);
            emit_stack_overflow(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_stack_limit_init:"), "{target:?}: {asm}");
            assert!(asm.contains("__rt_stack_overflow:"), "{target:?}: {asm}");
            assert!(asm.contains(getrlimit_call), "{target:?}: {asm}");
            assert!(asm.contains("_stack_limit"), "{target:?}: {asm}");
            assert!(asm.contains("_stack_limit_main"), "{target:?}: {asm}");
            assert!(asm.contains("_stack_err_msg"), "{target:?}: {asm}");
        }
    }

    /// Cdylib stack exhaustion must unwind through the active host boundary while
    /// retaining the standalone exit sequence as the inactive-boundary fallback.
    #[test]
    fn test_stack_overflow_escapes_active_cdylib_boundary() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            emit_stack_overflow(&mut emitter);
            let asm = emitter.output();
            assert!(
                asm.contains(crate::codegen_support::cdylib::BOUNDARY_ACTIVE),
                "{target:?}: {asm}"
            );
            assert!(
                asm.contains(crate::codegen_support::cdylib::BOUNDARY_STATUS),
                "{target:?}: {asm}"
            );
            assert!(asm.contains("__rt_throw_current"), "{target:?}: {asm}");
            let escape = asm.find(crate::codegen_support::cdylib::BOUNDARY_ACTIVE).unwrap();
            let exit = asm.rfind("__rt_runtime_fatal_exit").expect("standalone fallback exit");
            assert!(escape < exit, "the boundary escape must precede the standalone exit: {asm}");
            let report = asm.find("__rt_runtime_fatal_report").expect("standalone report");
            assert!(escape < report, "an active host boundary escapes before the stdout report: {asm}");
        }
    }

    /// The fatal reports the bare message (no legacy label, no newline) through the shared
    /// runtime-fatal path and ends through `__rt_runtime_fatal_exit`, which exits with php's 255.
    #[test]
    fn test_stack_overflow_reports_through_the_shared_fatal_path() {
        let len = STACK_OVERFLOW_MSG.len() - "Fatal error: ".len() - 1;
        for (target, length, exit) in [
            (Target::new(Platform::MacOS, Arch::AArch64), format!("mov x1, #{len}"), "b __rt_runtime_fatal_exit"),
            (Target::new(Platform::Linux, Arch::X86_64), format!("mov rsi, {len}"), "jmp __rt_runtime_fatal_exit"),
        ] {
            let mut emitter = Emitter::new(target);
            emit_stack_overflow(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains(&length), "{target:?}: {asm}");
            assert!(asm.contains("__rt_runtime_fatal_report"), "{target:?}: {asm}");
            assert!(asm.contains(exit), "{target:?}: {asm}");
        }
    }

    /// The reserve has to stay well below the default fiber stack, or the floor published
    /// on a coroutine stack would sit above its initial stack pointer and every generator
    /// body would trip the guard on its first frame.
    #[test]
    fn test_reserve_leaves_usable_room_on_a_default_fiber_stack() {
        let fiber_usable =
            i64::from(crate::codegen_support::runtime::fibers::FIBER_DEFAULT_STACK_SIZE);
        assert!(
            STACK_GUARD_RESERVE_BYTES * 8 <= fiber_usable,
            "reserve {STACK_GUARD_RESERVE_BYTES} is too large for a {fiber_usable}-byte fiber stack"
        );
        assert!(STACK_BUDGET_MIN_BYTES > STACK_GUARD_RESERVE_BYTES);
        assert!(STACK_BUDGET_FALLBACK_BYTES <= STACK_BUDGET_CAP_BYTES);
    }
}
