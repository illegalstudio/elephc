//! Purpose:
//! Exposes Memoir's consuming descriptor argument boundary to the compiler runtime.
//!
//! Called from:
//! - Runtime assembly orchestration and callable ABI integration tests.
//!
//! Key details:
//! - The compiler tests assert how the callback boundary appears on each target.

pub(crate) use elephc_memoir::callables::invoke_owned_args::emit_callable_invoke_owned_args;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::{Arch, Target};
    use crate::codegen_support::try_handlers::TRY_HANDLER_SLOT_SIZE;

    const FRAME_SIZE: usize = TRY_HANDLER_SLOT_SIZE + 128;
    const OWNER_RECORD: usize = 112;
    const OWNER_VISITOR: &str = "__rt_callable_owned_args_frame_owners";
    const HANDLER_OFFSET: usize = FRAME_SIZE - 16;
    const ARGUMENTS: usize = 16;
    const RESULT: usize = 24;
    const PENDING: usize = 32;
    const PREVIOUS: usize = 40;
    const OWNED_DESCRIPTOR: usize = 48;
    const INVOCATION_SCOPE: usize = 56;


    /// Owned descriptors, arguments, results and exception chains remain visible while paused.
    #[test]
    fn owned_argument_boundary_visits_all_suspended_owners_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_callable_invoke_owned_args(&mut emitter);
            let assembly = emitter.output();
            assert_eq!(assembly.matches("__rt_gc_frame_owner_slot").count(), 5, "{name}: {assembly}");
            let publish = assembly.find(OWNER_VISITOR).unwrap();
            let boundary = assembly.find("setjmp").unwrap();
            assert!(publish < boundary, "{name}: the handler must preserve the owner frame: {assembly}");
            for slot in [ARGUMENTS, OWNED_DESCRIPTOR, RESULT, PENDING, PREVIOUS] {
                let offset = FRAME_SIZE - 16 - slot;
                let address = if target.arch == Arch::AArch64 {
                    format!("add x0, x0, #{offset}")
                } else { format!("add rdi, {offset}") };
                assert!(assembly.contains(&address), "{name}: missing owner {slot}: {assembly}");
            }
            assert!(FRAME_SIZE - 16 - OWNER_RECORD >= TRY_HANDLER_SLOT_SIZE);
            assert!(assembly.matches("965:").count() >= 2, "{name}: both exits unlink the exact record");
        }
    }

    /// The invocation-site scope is copied through the exception boundary without shared state.
    #[test]
    fn owned_argument_boundary_frames_invocation_scope_on_all_targets() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_callable_invoke_owned_args(&mut emitter);
            let asm = emitter.output();
            let store = match target.arch {
                Arch::AArch64 => format!("stur x2, [x29, #-{INVOCATION_SCOPE}]"),
                Arch::X86_64 => {
                    format!("mov QWORD PTR [rbp - {INVOCATION_SCOPE}], rdx")
                }
            };
            let load = match target.arch {
                Arch::AArch64 => format!("ldur x2, [x29, #-{INVOCATION_SCOPE}]"),
                Arch::X86_64 => {
                    format!("mov rdx, QWORD PTR [rbp - {INVOCATION_SCOPE}]")
                }
            };
            let stored = asm
                .find(&store)
                .unwrap_or_else(|| panic!("{name}: missing framed scope store: {asm}"));
            let loaded = asm
                .find(&load)
                .unwrap_or_else(|| panic!("{name}: missing framed scope load: {asm}"));
            let invoke = asm[loaded..]
                .find(if target.arch == Arch::AArch64 {
                    "blr "
                } else {
                    "call r"
                })
                .map(|offset| offset + loaded)
                .unwrap();
            assert!(stored < loaded && loaded < invoke, "{name}: {asm}");
            assert!(!asm.contains("_callable_invocation_scope"), "{name}: {asm}");
        }
    }

    /// Runtime array helpers forward their callsite scope into every nested descriptor callback.
    #[test]
    fn boxed_callback_helpers_forward_invocation_scope_on_all_targets() {
        let helpers: [(&str, fn(&mut Emitter)); 4] = [
            (
                "array_reduce",
                crate::codegen_support::runtime::arrays::emit_array_reduce_boxed,
            ),
            (
                "array_predicate",
                crate::codegen_support::runtime::arrays::emit_array_predicate_boxed,
            ),
            (
                "array_walk",
                crate::codegen_support::runtime::arrays::emit_array_walk_boxed,
            ),
            (
                "array_udiff",
                crate::codegen_support::runtime::arrays::emit_array_udiff_uintersect,
            ),
        ];
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            for (helper_name, emit) in helpers {
                let mut emitter = Emitter::new(target);
                emit(&mut emitter);
                let asm = emitter.output();
                let invoke = asm
                    .find(if target.arch == Arch::AArch64 {
                        "bl __rt_callable_invoke_owned_args"
                    } else {
                        "call __rt_callable_invoke_owned_args"
                    })
                    .unwrap_or_else(|| panic!("{name}/{helper_name}: missing callback: {asm}"));
                let before = &asm[invoke.saturating_sub(500)..invoke];
                let scope_load = match target.arch {
                    Arch::AArch64 => "ldur x2, [x29",
                    Arch::X86_64 => "mov rdx, QWORD PTR [rbp",
                };
                assert!(
                    before.contains(scope_load),
                    "{name}/{helper_name}: missing framed scope forwarding: {before}",
                );
            }
        }
    }

    /// Darwin dead stripping keeps the shared body reachable from the borrowed-descriptor entry.
    #[test]
    fn owned_argument_shared_body_is_not_localized_across_darwin_atoms() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emitter.dead_strip = true;
            emit_callable_invoke_owned_args(&mut emitter);
            assert!(!emitter.take_internal_labels().contains("__rt_callable_owned_args_enter"), "{name}");
            let asm = emitter.output();
            assert!(asm.contains(".alt_entry __rt_callable_owned_args_enter\n"), "{name}");
            let borrowed = asm.split_once("__rt_callable_invoke_owned_descriptor_args:").unwrap().0;
            assert!(borrowed.contains("b __rt_callable_owned_args_enter\n"), "{name}");
        }
    }

    /// All five targets protect the callback and clear both owners before their release sites.
    #[test]
    fn owned_callback_args_are_cleaned_before_return_and_rethrow_on_all_targets() {
        assert_eq!(FRAME_SIZE % 16, 0);
        assert!(HANDLER_OFFSET - TRY_HANDLER_SLOT_SIZE >= OWNED_DESCRIPTOR);
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_callable_invoke_owned_args(&mut emitter);
            let asm = emitter.output();
            let setjmp = asm.find("setjmp").unwrap();
            let invoke = asm.find(if target.arch == Arch::AArch64 { "blr " } else { "call r" }).unwrap();
            let cleanup = asm.find("__rt_callable_owned_args_cleanup:").unwrap();
            let released = asm.find("__rt_decref_mixed").unwrap();
            let rethrow = asm.find("__rt_throw_current").unwrap();
            assert!(setjmp < invoke && invoke < cleanup && cleanup < released && released < rethrow, "{name}: {asm}");
            assert_eq!(asm.matches("__rt_decref_mixed").count(), 2, "{name}");
            assert_eq!(asm.matches("__rt_exception_chain").count(), 2, "{name}");
            assert!(asm.contains("__rt_callable_invoke_owned_descriptor_args:"), "{name}");
            assert_eq!(asm.matches("__rt_callable_descriptor_release").count(), 1, "{name}");
            for offset in [ARGUMENTS, RESULT, OWNED_DESCRIPTOR] {
                let clear = if target.arch == Arch::AArch64 {
                    format!("stur x10, [x29, #-{offset}]")
                } else {
                    format!("mov QWORD PTR [rbp - {offset}], r10")
                };
                assert!(asm[cleanup..rethrow].contains(&clear), "{name}: {asm}");
            }
            assert!(asm[rethrow..].contains("__rt_callable_owned_args_return:"), "{name}");
            assert!(asm.contains(elephc_memoir::exception_state::CALL_FRAME_CHAIN.symbol()), "{name}");
            assert!(asm.contains("_rt_diag_suppression"), "{name}");
        }
    }
}
