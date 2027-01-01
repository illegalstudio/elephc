//! Purpose:
//! Contains ABI regression tests for basics helper behavior.
//! Checks emitted assembly fragments rather than running linked programs.
//!
//! Called from:
//! - `crate::codegen_support::abi::tests` through Rust test harness
//!
//! Key details:
//! - Assertions pin register, stack, relocation, and platform-specific instruction choices.

use super::*;

/// Verifies AArch64 truthiness helpers use a short inverse branch followed by a
/// wide-range unconditional branch, avoiding `cbz`/`cbnz` fixup overflows in very
/// large generated functions.
#[test]
fn test_emit_branch_helpers_use_long_range_aarch64_sequence() {
    let mut emitter = test_emitter();
    emit_branch_if_int_result_zero(&mut emitter, "zero_label");
    emit_branch_if_int_result_nonzero(&mut emitter, "nonzero_label");

    assert_eq!(
        emitter.output(),
        concat!(
            "    cbnz x0, 1f\n",
            "    b zero_label\n",
            "1:\n",
            "    cbz x0, 1f\n",
            "    b nonzero_label\n",
            "1:\n",
        )
    );
}

/// Verifies equality dispatch uses the wide unconditional transfer on AArch64 and a direct
/// conditional branch on x86_64 after the caller has emitted its comparison.
#[test]
fn test_emit_branch_if_equal_wide() {
    let mut aarch64 = test_emitter();
    emit_branch_if_equal_wide(&mut aarch64, "equal_label");
    assert_eq!(aarch64.output(), "    b.ne 1f\n    b equal_label\n1:\n");

    let mut x86_64 = test_emitter_x86();
    emit_branch_if_equal_wide(&mut x86_64, "equal_label");
    assert_eq!(x86_64.output(), "    je equal_label\n");
}

/// Raw receiver and comparison checks use wide transfers on every supported ARM64 target.
#[test]
fn test_emit_raw_zero_and_unequal_branches_on_all_targets() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        let register = if target.arch == Arch::AArch64 { "x1" } else { "rdx" };
        emit_branch_if_zero_wide(&mut emitter, register, "zero");
        emit_branch_if_not_equal_wide(&mut emitter, "unequal");
        let expected = if target.arch == Arch::AArch64 {
            "    cbnz x1, 1f\n    b zero\n1:\n    b.eq 1f\n    b unequal\n1:\n"
        } else {
            "    test rdx, rdx\n    je zero\n    jne unequal\n"
        };
        assert_eq!(emitter.output(), expected, "{name}");
    }
}

/// Tests frame setup and teardown for a small frame (64 bytes).
/// Verifies that the prologue allocates 64 bytes, saves FP/LR at sp+#48,
/// sets up x29 as the frame pointer, and that restore/return undo this correctly
/// via the frame-pointer-anchored restore. The footer stays live until both loads finish.
#[test]
fn test_emit_frame_helpers_small_frame() {
    let mut emitter = test_emitter();
    emit_frame_prologue(&mut emitter, 64);
    emit_frame_restore(&mut emitter, 64);
    emit_return(&mut emitter);

    assert_eq!(
        emitter.output(),
        concat!(
            "    ; prologue\n",
            "    sub sp, sp, #64\n",
            "    stp x29, x30, [sp, #48]\n",
            "    add x29, sp, #48\n",
            "    mov x9, x29\n",
            "    ldp x29, x30, [x9]\n",
            "    add sp, x9, #16\n",
            "    ret\n",
        )
    );
}

/// Verifies the frame prologue rejects a frame too small to hold the x29/x30 footer
/// (`frame_size < 16`) with a clear assertion message in every build, instead of
/// underflowing the `frame_size - 16` footer-offset subtraction into a corrupt offset.
#[test]
#[should_panic(expected = "frame_size must reserve the 16-byte frame footer")]
fn test_emit_frame_prologue_rejects_undersized_frame() {
    let mut emitter = test_emitter();
    emit_frame_prologue(&mut emitter, 8);
}

/// Verifies frame restore also rejects a frame smaller than its fixed footer in release builds.
#[test]
#[should_panic(expected = "frame_size must reserve the 16-byte frame footer")]
fn test_emit_frame_restore_rejects_undersized_frame() {
    let mut emitter = test_emitter();
    emit_frame_restore(&mut emitter, 8);
}

/// Routes process-exit helpers through the active cdylib exception boundary on both targets.
#[test]
fn test_emit_exit_recovers_through_cdylib_boundary() {
    for target in [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ] {
        let mut emitter = Emitter::new_cdylib(target);
        emit_exit(&mut emitter, 7);
        let asm = emitter.output();
        assert!(asm.contains("_elephc_boundary_active"));
        assert!(asm.contains("_elephc_boundary_status"));
        assert!(asm.contains("__rt_throw_current"));
    }
}

/// Tests that string return values (pointer in x1, length in x2) are preserved
/// across function boundaries by storing them to the caller's stack frame at negative
/// offsets and restoring them after the call. Uses offset 32 for both stores.
#[test]
fn test_emit_preserve_and_restore_return_value_for_strings() {
    let mut emitter = test_emitter();
    emit_preserve_return_value(&mut emitter, &PhpType::Str, 32);
    emit_restore_return_value(&mut emitter, &PhpType::Str, 32);

    assert_eq!(
        emitter.output(),
        concat!(
            "    stur x1, [x29, #-32]\n",
            "    stur x2, [x29, #-24]\n",
            "    ldur x1, [x29, #-32]\n",
            "    ldur x2, [x29, #-24]\n",
        )
    );
}

/// The `--web` exit with the bridge's return value tells the exit hook that
/// value, as every other exit does: the hook decides from it whether the run
/// and an open transaction failed, and was told whatever the output flush
/// left in the argument register (review).
#[test]
fn test_web_exit_tells_the_hook_the_exit_status() {
    for (target, stash, argument, hook_call) in [
        (Target::new(Platform::MacOS, Arch::AArch64), "mov x19, x0", "mov x0, x19", "bl _elephc_probe_apm_flush"),
        (Target::new(Platform::Linux, Arch::X86_64), "mov rbx, rax", "mov edi, ebx", "call elephc_probe_apm_flush"),
    ] {
        let mut emitter = Emitter::new(target);
        emitter.exit_hook = Some(hook_call.split_whitespace().last().unwrap().to_string());
        emit_exit_with_result_reg(&mut emitter);
        let asm = emitter.output();
        let lines: Vec<&str> = asm.lines().map(str::trim).collect();
        let hook = lines.iter().position(|line| line.starts_with(hook_call)).expect("the hook is called");
        let flush = lines.iter().position(|line| line.contains("__rt_ob_flush_all")).expect("output is flushed");
        assert!(lines[..flush].iter().any(|line| line.starts_with(stash)), "{asm}");
        assert!(
            lines[flush + 1..hook].iter().any(|line| line.starts_with(argument)),
            "the status is loaded between the flush and the hook:\n{asm}"
        );
    }
}

/// A runtime helper's exit shuts the hosted extensions down through `__rt_run_exit_hook`, told
/// the exit status after the output flush, although the runtime's emitter has no exit hook.
#[test]
fn test_runtime_exit_runs_the_hosted_extension_shutdown() {
    for (target, argument, hook_call) in [
        (Target::new(Platform::MacOS, Arch::AArch64), "mov x0, #0", "bl __rt_run_exit_hook"),
        (Target::new(Platform::Linux, Arch::AArch64), "mov x0, #0", "bl __rt_run_exit_hook"),
        (Target::new(Platform::Linux, Arch::X86_64), "mov edi, 0", "call __rt_run_exit_hook"),
    ] {
        let mut emitter = Emitter::new(target);
        emit_runtime_exit(&mut emitter, 0);
        let asm = emitter.output();
        let lines: Vec<&str> = asm.lines().map(str::trim).collect();
        let flush = lines.iter().position(|line| line.contains("__rt_ob_flush_all")).expect("output is flushed");
        let hook = lines.iter().position(|line| line.starts_with(hook_call)).expect("the hook is called");
        assert!(flush < hook, "{asm}");
        assert!(lines[flush + 1..hook].iter().any(|line| line.starts_with(argument)), "{asm}");
    }
}
