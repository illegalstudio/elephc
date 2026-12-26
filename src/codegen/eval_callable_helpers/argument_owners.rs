//! Purpose:
//! Exposes Memoir's descriptor-owner list for eval argument adaptation.
//!
//! Called from:
//! - Native eval method and constructor argument wrappers.
//!
//! Key details:
//! - The compiler tests compare native assembly in all target emission modes.

pub(super) use elephc_memoir::callables::argument_owners::emit_eval_argument_owners as emit;
pub(in crate::codegen) use elephc_memoir::callables::argument_owners::{
    begin_eval_argument_owners as begin, finish_eval_argument_owners as finish,
    keep_eval_argument_owner as keep,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::{emit::Emitter, platform::{Arch, Target}, try_handlers::TRY_HANDLER_SLOT_SIZE};

    const KEEP: &str = "__elephc_eval_callable_argument_keep";
    const RELEASE: &str = "__elephc_eval_callable_arguments_release";
    const VISITOR: &str = "__elephc_eval_callable_argument_frame_owners";

    /// Preserves assembly and internal labels captured from the original compiler at efc6f031c5.
    #[test]
    fn memoir_remaining_ownership_preserves_eval_assembly() {
        use crate::codegen_support::{emit::Emitter, platform::Target};
        use sha2::{Digest, Sha256};

        let mut fingerprints = Vec::new();
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for mode in 0..6 {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emitter.pic_data_refs = mode == 1 || mode == 2;
                emitter.cdylib_boundary = mode == 2 || mode == 3;
                emitter.phpext_output = mode == 4;
                emitter.dead_strip = mode == 5;
                super::emit(&mut emitter);
                let mut labels = emitter.take_internal_labels().into_iter().collect::<Vec<_>>();
                labels.sort();
                let hash = Sha256::digest(format!("{}\n{labels:?}", emitter.output()));
                fingerprints.push(format!("{name} {mode} {hash:x}"));
            }
        }
        assert_eq!(fingerprints.join("\n"), include_str!("memoir_argument_owners_baseline.txt").trim());
    }

    /// All bridges publish a complete fixed cleanup record and detach it before normal draining.
    #[test]
    fn eval_callable_argument_owners_cover_all_bridge_layouts_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for (context, footer, base, boxed) in [(64, 48, 128, false), (64, 48, 128, true), (72, 64, 144, true)] {
                let mut emitter = Emitter::new(target);
                begin(&mut emitter, context, footer);
                keep(&mut emitter, context);
                finish(&mut emitter, context, footer, base + TRY_HANDLER_SLOT_SIZE, boxed, "done");
                let asm = emitter.output();
                let publish = asm.find("publish temporary call operand owner").unwrap();
                let adopt = asm.find(KEEP).unwrap();
                let detach = asm.find("detach temporary call operand owner").unwrap();
                let drain = asm.rfind(RELEASE).unwrap();
                assert!(publish < adopt && adopt < detach && detach < drain, "{name}: {asm}");
                assert!(asm.contains(VISITOR), "{name}: enumerate descriptor edges inside saved Fiber graphs");
                assert_eq!(asm.contains("__rt_cleanup_preserve_exception"), boxed, "{name}: result retirement");
                if target.arch == Arch::AArch64 {
                    assert!(asm.contains(&format!("sub sp, x29, #{footer}")), "{name}: recover failed staging");
                    assert!(asm.contains(&format!("[sp, #{}]", footer + 48)), "{name}: fixed record payload");
                } else {
                    assert!(asm.contains(&format!("lea rsp, [rbp - {}]", base + TRY_HANDLER_SLOT_SIZE)),
                        "{name}: recover the original bridge frame");
                    assert!(asm.contains(&format!("[rbp - {}]", context + 8)), "{name}: private head");
                }
            }
        }
    }

    /// Reentrant cleanup sees a detached node, and every descriptor release has its own boundary.
    #[test]
    fn eval_callable_argument_owner_drain_detaches_before_releasing_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit(&mut emitter);
            let asm = emitter.output();
            let body = asm.split(&format!("{RELEASE}:\n")).nth(1).unwrap();
            let free = body.find("__rt_heap_free").unwrap();
            let release = body.find("__rt_callable_descriptor_release").unwrap();
            let boundary = body.find("__rt_cleanup_preserve_exception").unwrap();
            assert!(free < release && release < boundary, "{name}: {body}");
            assert!(!body.contains("__rt_throw_current"), "{name}: cleanup cannot unwind into Rust");
            assert!(asm.contains("__rt_gc_candidate_live"), "{name}: static descriptors need no owner");
            let visitor = asm.split(&format!("{VISITOR}:\n")).nth(1).unwrap();
            assert!(visitor.contains("__rt_gc_frame_owner_slot"), "{name}: account each descriptor edge");
            for entry in ["__rt_heap_alloc", "__rt_heap_free", "__rt_cleanup_preserve_exception"] {
                assert!(!visitor.contains(entry), "{name}: the GC visitor cannot mutate owners");
            }
        }
    }
}
