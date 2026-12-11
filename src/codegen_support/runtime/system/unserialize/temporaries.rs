//! Purpose:
//! Retains hydration data while the current wire stream can still reference its decoded values.
//!
//! Called from:
//! - Hydration-hook argument adaptation and parser-context completion.
//!
//! Key details:
//! - List nodes own their data payload and record the parser nesting depth that created them.
//! - A completed context detaches only its prefix before restoring any suspended outer parser.
//! - Bounded cleanup finishes every release and retires a discarded parse result before throwing.

use crate::codegen_support::emit::Emitter;
use elephc_memoir::scoped_owners;

/// Emits context-owned data retention, prefix detachment and bounded completion helpers.
pub(super) fn emit_unserialize_temporaries(emitter: &mut Emitter) {
    scoped_owners::emit_defer_unserialize_data(emitter);
    scoped_owners::emit_detach_unserialize_data(emitter);
    scoped_owners::emit_finish_unserialize_data(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Context cleanup is bounded and discards the otherwise-returned value before propagating a throw.
    #[test]
    fn hydration_temporary_cleanup_is_bounded_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_unserialize_temporaries(&mut emitter);
            let asm = emitter.output();
            let (defer, detach) = asm.split_once("__rt_unserialize_detach_data:").unwrap();
            let (detach, finish) = detach.split_once("__rt_unserialize_finish_data:").unwrap();
            let (defer_frame, detach_frame) = if name == "linux-x86_64" {
                ("sub rsp, 16", "sub rsp, 32")
            } else {
                ("sub sp, sp, #32", "sub sp, sp, #48")
            };
            assert!(defer.contains(defer_frame), "{name}: saved data must fit above the callee stack");
            assert!(detach.contains(detach_frame), "{name}: cursor spills must fit below the frame footer");
            assert!(detach.contains("_unser_active") && detach.contains("_unser_temporaries"), "{name}");
            let (depth_load, depth_compare) = if name == "linux-x86_64" {
                ("mov rcx, QWORD PTR [rip + _unser_active]", "cmp r10, rcx")
            } else {
                ("ldr x11, [x9]", "cmp x10, x11")
            };
            assert!(detach.find(depth_load).unwrap() < detach.find(depth_compare).unwrap(),
                "{name}: compare the same active-depth register that was loaded");
            assert!(!detach.contains("__rt_heap_free"), "{name}: detachment must not invoke PHP");
            assert_eq!(finish.matches("__rt_cleanup_invoke").count(), 2, "{name}");
            assert!(finish.find("__rt_decref_any").unwrap() < finish.find("__rt_decref_mixed").unwrap(), "{name}");
            assert!(finish.find("__rt_decref_mixed").unwrap() < finish.find("__rt_throw_current").unwrap(), "{name}");
        }
    }
}
