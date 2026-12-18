//! Purpose:
//! Checks the shared Memoir callable-invoker exit assembly on compiler targets.
//!
//! Called from:
//! - Compiler runtime unit tests.
//!
//! Key details:
//! - Exercises the compiler host ABI with the shared owner release routines.

mod tests {
    use crate::codegen_support::{emit::Emitter, platform::{Arch, Target}};
    use elephc_memoir::callables::invoker_exit::{emit_invoker_exits, INVOKER_EXIT_ESCAPE, INVOKER_EXIT_NORMAL};

    /// The normal exit keeps the boxed result across every owner release on every target.
    ///
    /// Only one boxed Mixed pointer reaches this routine: the invoker boxes strings (pointer and
    /// length pair), floats and every other result kind into one cell before the exit call, so
    /// the result register never holds a pair that a release call could clobber. The routine
    /// stores that pointer into owner slot `count` before the first release, the release loop
    /// stops below `count` (so the slot is never released), each release call is preceded by a
    /// reload of the owner pointer into the argument register, and the pointer is reloaded from
    /// the slot after the last release and re-parked in the frame across the boundary pop.
    #[test]
    fn normal_exit_preserves_the_boxed_result_across_releases_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let x86 = matches!(target.arch, Arch::X86_64);
            let mut emitter = Emitter::new(target);
            emit_invoker_exits(&mut emitter);
            let assembly = emitter.output();
            let asm = assembly.split(&format!("{INVOKER_EXIT_ESCAPE}:")).next().unwrap();
            let lines: Vec<&str> = asm.lines().map(str::trim).collect();
            let position = |needle: &str| {
                lines.iter().position(|line| line.starts_with(needle))
                    .unwrap_or_else(|| panic!("{name}: missing {needle}\n{asm}"))
            };
            let is_call = |line: &&str| line.contains("__rt_decref_any") || line.contains("__rt_callable_descriptor_release");
            let first_call = lines.iter().position(|l| is_call(l)).unwrap();
            let last_call = lines.iter().rposition(|l| is_call(l)).unwrap();
            assert_eq!(lines.iter().filter(|l| is_call(l)).count(), 2, "{name}: one release call per entry kind");
            // The result register is stored through the slot address register before any release.
            let store = if x86 { "mov QWORD PTR [rcx], rax" } else { "str x0, [x12]" };
            let load = if x86 { "mov rax, QWORD PTR [rcx]" } else { "ldr x0, [x12]" };
            assert!(lines[..first_call].iter().any(|l| *l == store), "{name}: result stored before the first release\n{asm}");
            // Each release is fed from a slot reload, never from the result's old value.
            let loop_label = position("__rt_invoker_exit_normal_loop:");
            let done_label = position("__rt_invoker_exit_normal_done:");
            assert!(loop_label < first_call && last_call < done_label, "{name}: calls sit inside the loop");
            assert!(lines[loop_label..first_call].iter().any(|l| *l == load), "{name}: owner reloaded before release");
            // The loop bound compares against `count` and exits unsigned-at-or-above, so slot `count` survives.
            let exit_branch = if x86 { "jae __rt_invoker_exit_normal_done" } else { "b.hs __rt_invoker_exit_normal_done" };
            assert!(lines[loop_label..first_call].iter().any(|l| *l == exit_branch), "{name}: loop bound");
            // After the loop the pointer is reloaded from slot `count` before any further call.
            let after = &lines[done_label..];
            let reload = after.iter().position(|l| *l == load).unwrap_or_else(|| panic!("{name}: no reload\n{asm}"));
            let next_call = after.iter().position(|l| l.starts_with("bl ") || l.starts_with("call ")).unwrap_or(usize::MAX);
            assert!(reload < next_call, "{name}: result reloaded before the boundary pop and unlink calls");
            // The final value returned is the one parked in the frame slot, not a scratch leftover.
            let final_reload = if x86 { "mov rax, QWORD PTR [rbp - 64]" } else { "ldur x0, [x29, #-64]" };
            assert!(lines.iter().any(|l| *l == final_reload), "{name}: final reload of the parked result\n{asm}");
        }
    }

    /// Both routines are global symbols on every target and reach the right release entries.
    #[test]
    fn exit_routines_are_global_and_call_the_release_entries_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_invoker_exits(&mut emitter);
            let asm = emitter.output();
            for label in [INVOKER_EXIT_NORMAL, INVOKER_EXIT_ESCAPE] {
                assert!(asm.contains(&format!("\n{}:", target.extern_symbol(label)))
                    || asm.contains(&format!("\n{label}:")), "{name}: {label} is not a label");
                assert!(asm.contains(&format!(".globl {}", target.extern_symbol(label)))
                    || asm.contains(&format!(".globl {label}")), "{name}: {label} is not global");
            }
            assert_eq!(asm.matches("__rt_cleanup_invoke").count(), 1, "{name}: one guarded cleanup call");
            assert!(asm.contains("__rt_callable_descriptor_release"), "{name}");
            assert!(asm.contains("__rt_decref_any"), "{name}");
            assert!(asm.contains(elephc_memoir::exception_state::HANDLER_CHAIN.symbol()) && asm.contains("_rt_diag_suppression"), "{name}");
        }
    }
}
