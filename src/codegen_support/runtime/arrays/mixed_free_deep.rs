//! Purpose:
//! Preserves compiler imports and tests for Memoir value storage.
//!
//! Called from:
//! - Compiler memory emission and its integration tests.
//!
//! Key details:
//! - Runs only in the compiler and preserves the generated target assembly.

use crate::codegen_support::{emit::Emitter, RuntimeFeatures};
/// Emits the existing helper using only its reviewed memory feature gates.
pub fn emit_mixed_free_deep(emitter: &mut Emitter, features: RuntimeFeatures) {
    elephc_memoir::values::mixed_free_deep::emit_mixed_free_deep(emitter, features.into());
}

#[cfg(test)]
mod tests {
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::{Arch, Platform, Target};
    use crate::ir::ResourceCleanupKind;

    use super::*;

    /// One target's ladder shapes: the dispatch test and the branch taken by each gated arm.
    struct LadderShapes {
        platform: Platform,
        arch: Arch,
        compare: &'static str,
        popen_branch: &'static str,
        dir_branch: &'static str,
        process_branch: &'static str,
    }

    const LADDERS: &[LadderShapes] = &[
        LadderShapes {
            platform: Platform::MacOS,
            arch: Arch::AArch64,
            compare: "cmp x9, #",
            popen_branch: "b.eq __rt_mixed_free_deep_resource_popen\n",
            dir_branch: "b.eq __rt_mixed_free_deep_resource_dir\n",
            process_branch: "b.eq __rt_mixed_free_deep_resource_proc\n",
        },
        LadderShapes {
            platform: Platform::Linux,
            arch: Arch::X86_64,
            compare: "cmp r9, ",
            popen_branch: "je __rt_mixed_free_deep_resource_popen\n",
            dir_branch: "je __rt_mixed_free_deep_resource_dir\n",
            process_branch: "je __rt_mixed_free_deep_resource_proc\n",
        },
    ];

    /// Emits the helper for one target and feature set.
    fn emit_for(shapes: &LadderShapes, features: RuntimeFeatures) -> String {
        let mut emitter = Emitter::new(Target::new(shapes.platform, shapes.arch));
        emit_mixed_free_deep(&mut emitter, features);
        emitter.output()
    }

    /// Returns a feature set with only the named resource kinds enabled.
    fn only(popen: bool, directory: bool) -> RuntimeFeatures {
        RuntimeFeatures {
            popen_resource: popen,
            directory_resource: directory,
            ..RuntimeFeatures::none()
        }
    }

    /// Only childless tags reach the frameless heap release on every supported target.
    #[test]
    fn childless_mixed_boxes_tail_release_before_the_cleanup_frame() {
        for name in [
            "macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_mixed_free_deep(&mut emitter, RuntimeFeatures::none());
            let asm = emitter.output();
            let (gate, cleanup) = asm.split_once("__rt_mixed_free_deep_with_child:\n").unwrap();
            let (checks, release) = gate.split_once("__rt_mixed_free_deep_childless:\n").unwrap();
            let (string, scalar, null, tail, frame) = match target.arch {
                Arch::AArch64 => (
                    "cmp x9, #1\n    b.eq __rt_mixed_free_deep_with_child",
                    "cmp x9, #3\n    b.ls __rt_mixed_free_deep_childless",
                    "cmp x9, #8\n    b.ne __rt_mixed_free_deep_with_child",
                    "b __rt_heap_free", "stp x29, x30",
                ),
                Arch::X86_64 => (
                    "cmp r10, 1\n    je __rt_mixed_free_deep_with_child",
                    "cmp r10, 3\n    jbe __rt_mixed_free_deep_childless",
                    "cmp r10, 8\n    jne __rt_mixed_free_deep_with_child",
                    "jmp __rt_heap_free", "push rbp",
                ),
            };
            assert!(checks.find(string).unwrap() < checks.find(scalar).unwrap(), "{name}");
            assert!(checks.find(scalar).unwrap() < checks.find(null).unwrap(), "{name}");
            assert_eq!(release.trim(), tail, "{name}");
            assert!(cleanup.contains(frame), "{name}");
        }
    }

    /// The two kind-specific destructor arms appear only for a program whose EIR can produce
    /// that kind, and each one follows its OWN bit.
    ///
    /// Both directions are checked, because an "is it absent" assertion alone passes just as
    /// well against an emitter that has stopped emitting anything at all. The two bits are then
    /// checked independently: they are separate producers, and a gate written as one shared
    /// condition would still satisfy a both-on/both-off test.
    #[test]
    fn the_kind_specific_destructor_arms_follow_their_producers() {
        for shapes in LADDERS {
            let arch = shapes.arch;

            let wide = emit_for(shapes, RuntimeFeatures::all());
            assert!(wide.contains(shapes.popen_branch), "{arch:?}: popen arm must be emitted");
            assert!(wide.contains(shapes.dir_branch), "{arch:?}: directory arm must be emitted");
            assert!(
                wide.contains("__rt_pclose"),
                "{arch:?}: the popen arm is the only runtime reference to the pclose helper"
            );
            assert!(
                wide.contains("__rt_closedir"),
                "{arch:?}: the directory arm is the only runtime reference to the closedir helper"
            );

            let narrow = emit_for(shapes, RuntimeFeatures::none());
            assert!(!narrow.contains(shapes.popen_branch), "{arch:?}: popen arm must be gone");
            assert!(!narrow.contains(shapes.dir_branch), "{arch:?}: directory arm must be gone");
            assert!(
                !narrow.contains("__rt_pclose"),
                "{arch:?}: nothing may still reach the pclose helper, or pclose stays imported"
            );
            assert!(
                !narrow.contains("__rt_closedir"),
                "{arch:?}: nothing may still reach the closedir helper, or closedir, globfree \
                 and close stay imported"
            );

            let popen_only = emit_for(shapes, only(true, false));
            assert!(
                popen_only.contains(shapes.popen_branch) && !popen_only.contains(shapes.dir_branch),
                "{arch:?}: the popen bit must select the popen arm alone"
            );

            let dir_only = emit_for(shapes, only(false, true));
            assert!(
                dir_only.contains(shapes.dir_branch) && !dir_only.contains(shapes.popen_branch),
                "{arch:?}: the directory bit must select the directory arm alone"
            );
        }
    }

    /// The kinds with no producing builtin are NOT gated and must survive the narrowest build.
    ///
    /// Kind 1 closes with a raw syscall on AArch64 and imports nothing, and kind 2 is stamped by
    /// the runtime helper `__rt_hash_init` rather than by a lowering, so no EIR call names it and
    /// no feature bit could honestly carry it. Gating either by mistake would leak a descriptor or
    /// a hash context in exactly the programs that never mention a directory or a pipe.
    #[test]
    fn the_ungated_kinds_survive_the_narrowest_build() {
        for shapes in LADDERS {
            let arch = shapes.arch;
            let narrow = emit_for(shapes, RuntimeFeatures::none());
            assert!(
                narrow.contains("__rt_mixed_free_deep_resource_stream:\n"),
                "{arch:?}: the kind 1 stream arm is not gated"
            );
            assert!(
                narrow.contains("__rt_hash_ctx_free"),
                "{arch:?}: the kind 2 hash-context arm is not gated"
            );
            assert!(
                narrow.contains("__rt_mixed_free_deep_box:\n"),
                "{arch:?}: the generic box-free path must survive the gating"
            );
        }
    }

    /// Stream cleanup preserves fd 0, 1, and 2 aliases on every supported architecture.
    #[test]
    fn stream_cleanup_preserves_standard_stream_aliases() {
        for shapes in LADDERS {
            let arch = shapes.arch;
            let narrow = emit_for(shapes, RuntimeFeatures::none());
            match arch {
                Arch::AArch64 => {
                    assert!(narrow.contains("cmp x0, #2"), "{arch:?}");
                    assert!(
                        narrow.contains("b.ls __rt_mixed_free_deep_box"),
                        "{arch:?}"
                    );
                }
                Arch::X86_64 => {
                    assert!(narrow.contains("cmp rdi, 2"), "{arch:?}");
                    assert!(
                        narrow.contains("jbe __rt_mixed_free_deep_box"),
                        "{arch:?}"
                    );
                }
            }
        }
    }

    /// The ladder tests the SAME number the lowering stamps.
    ///
    /// `RuntimeFnId::resource_cleanup_kind` is the one authority: the lowering stamps `resource_kind()`
    /// into the Mixed high payload word, and `lowered_runtime_features` turns that same answer
    /// into the bit gating the arm here. Nothing else ties this emitter's literal to it, so
    /// renumbering a kind on one side only is caught here rather than by a resource that quietly
    /// stops being released.
    #[test]
    fn each_arm_matches_the_kind_its_producer_stamps() {
        for shapes in LADDERS {
            let arch = shapes.arch;
            let wide = emit_for(shapes, RuntimeFeatures::all());
            for (kind, branch) in [
                (ResourceCleanupKind::PopenPipe, shapes.popen_branch),
                (ResourceCleanupKind::Directory, shapes.dir_branch),
                (ResourceCleanupKind::Process, shapes.process_branch),
            ] {
                let dispatch =
                    format!("{}{}\n    {}", shapes.compare, kind.resource_kind(), branch);
                assert!(
                    wide.contains(&dispatch),
                    "{arch:?}: {kind:?} must dispatch on the kind its producer stamps ({}), \
                     not on some other number:\n{wide}",
                    kind.resource_kind()
                );
            }
        }
    }

    /// Process cleanup only references the optional bridge slot when its producer is present.
    #[test]
    fn process_release_is_emitted_only_for_process_resources() {
        let label = "__rt_mixed_free_deep_resource_proc:\n";
        let slot = elephc_memoir::values::mixed_free_deep::PROC_RELEASE.symbol;
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut plain = Emitter::new(target);
            emit_mixed_free_deep(&mut plain, RuntimeFeatures::none());
            let assembly = plain.output();
            assert!(!assembly.contains(label), "{name}");
            assert!(!assembly.contains(slot), "{name}");

            let mut proc = Emitter::new(target);
            emit_mixed_free_deep(
                &mut proc,
                RuntimeFeatures { process_resource: true, ..RuntimeFeatures::none() },
            );
            let assembly = proc.output();
            let (_, arm) = assembly.split_once(label).unwrap();
            let (arm, _) = arm.split_once("__rt_mixed_free_deep_string:\n").unwrap();
            assert!(arm.contains(slot), "{name}");
            let (sentinel, call) = match target.arch {
                Arch::AArch64 => ("tbnz x0, #63", "blr x9"),
                Arch::X86_64 => ("js __rt_mixed_free_deep_box", "call r9"),
            };
            assert!(arm.find(sentinel).unwrap() < arm.find(call).unwrap(), "{name}");

        }
    }

    /// A throwing onClose() already closed the descriptor in its unwind guard (pclose for a
    /// pipe), so the implicit release must branch past its own close on the reported throw
    /// instead of closing a descriptor number that may have been reused; a stream still
    /// retires its read-ahead block, EOF flag and chunk size first.
    #[test]
    fn a_throwing_close_hook_skips_the_second_close() {
        for shapes in LADDERS {
            let arch = shapes.arch;
            let wide = emit_for(shapes, RuntimeFeatures::all());
            let (stream_skip, popen_skip, close) = if arch == Arch::AArch64 {
                ("cbnz x9, __rt_mixed_free_deep_box\n", "cbnz x0, __rt_mixed_free_deep_box\n", "svc #")
            } else {
                ("jne __rt_mixed_free_deep_box\n", "jnz __rt_mixed_free_deep_box\n", "call close\n")
            };
            // -- a dropped stream still retires its read-ahead state, then skips only the close --
            let body = &wide[wide.find("__rt_mixed_free_deep_resource_stream:").unwrap()..];
            let hook = body.find("__rt_user_filter_close_fd").expect("close hook");
            let retire = hook + body[hook..].find("__rt_ra_retire_fd").expect("retire");
            for marker in ["_php_wrapper_fds", "_stream_origin"] {
                assert!(body[hook..retire].contains(marker), "{arch:?}: stale {marker} on descriptor reuse");
            }
            let guard = hook + body[hook..].find(stream_skip).expect("throw check");
            let closed = hook + body[hook..].find(close).expect("native close");
            assert!(retire < guard && guard < closed, "{arch:?}: stream arm must retire, then skip the close after a throw");
            // -- a dropped pipe was already pclosed by the unwind guard --
            let body = &wide[wide.find("__rt_mixed_free_deep_resource_popen:").unwrap()..];
            let hook = body.find("__rt_user_filter_close_fd").expect("close hook");
            let guard = hook + body[hook..].find(popen_skip).expect("throw check");
            let closed = body.find("__rt_pclose").expect("pclose");
            assert!(hook < guard && guard < closed, "{arch:?}: popen arm must skip pclose after a throw");
        }
    }
}
