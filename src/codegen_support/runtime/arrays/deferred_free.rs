//! Purpose:
//! Preserves compiler integration tests and compatibility imports for Memoir emitters.
//!
//! Called from:
//! - The elephc compiler memory subsystem.
//!
//! Key details:
//! - This code runs in the compiler and emits assembly; it is never a target-program library.

pub use elephc_memoir::deferred_free::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::Target;

    /// Every supported target, in both data-addressing modes.
    fn each_target(mut check: impl FnMut(&str, bool, Emitter)) {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for pic in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emitter.pic_data_refs = pic;
                check(name, pic, emitter);
            }
        }
    }

    /// The three helpers exist on every target, and the drain frees through the protected
    /// cleanup boundary rather than calling a deep-free routine bare.
    #[test]
    fn deferred_free_helpers_cover_all_targets() {
        each_target(|name, pic, mut emitter| {
            emit_deferred_free(&mut emitter);
            let asm = emitter.output();
            for label in ["__rt_free_defer:", "__rt_free_deferred_dispatch:", "__rt_free_drain:"] {
                assert!(asm.contains(label), "{name}, pic={pic}: missing {label}\n{asm}");
            }
            let drain = &asm[asm.find("__rt_free_drain:").unwrap()..];
            assert!(drain.contains("__rt_cleanup_invoke"), "{name}, pic={pic}\n{drain}");
            for routine in ["__rt_array_free_deep", "__rt_hash_free_deep", "__rt_object_free_deep", "__rt_mixed_free_deep"] {
                assert!(asm.contains(routine), "{name}, pic={pic}: dispatch misses {routine}");
                assert!(!drain.contains(routine), "{name}, pic={pic}: drain must not call {routine} bare");
            }
        });
    }

    /// A popped container gets its zero refcount back before it is freed, and the loop
    /// re-reads the list head after every release so newly parked children are not lost.
    #[test]
    fn drain_restores_the_refcount_and_rereads_the_head() {
        each_target(|name, pic, mut emitter| {
            emit_deferred_free(&mut emitter);
            let asm = emitter.output();
            let drain = &asm[asm.find("__rt_free_drain_loop:").unwrap()..];
            let clear = drain.find("str wzr, [x1, #-12]").or_else(|| drain.find("mov DWORD PTR [rsi - 12], 0"));
            let invoke = drain.find("__rt_cleanup_invoke").unwrap();
            assert!(clear.is_some_and(|clear| clear < invoke), "{name}, pic={pic}\n{drain}");
            let back = drain.find("__rt_free_drain_loop\n").unwrap();
            assert!(invoke < back, "{name}, pic={pic}: the loop must continue after each release\n{drain}");
        });
    }

    /// The release tail parks only beneath a draining frame and only near the stack floor,
    /// and otherwise reaches the deep-free routine unchanged.
    #[test]
    fn release_tail_checks_the_frame_bit_before_the_stack_floor() {
        each_target(|name, pic, mut emitter| {
            emit_release_or_defer(&mut emitter, "__rt_array_free_deep");
            let asm = emitter.output();
            let frame = asm.find("_gc_release_suppressed").unwrap();
            let floor = asm.find(elephc_memoir::stacks::STACK_LIMIT_SYMBOL).unwrap();
            let park = asm.find("__rt_free_defer").unwrap();
            let direct = asm.find("__rt_array_free_deep_direct:").unwrap();
            assert!(frame < floor && floor < park && park < direct, "{name}, pic={pic}\n{asm}");
            assert!(asm[direct..].contains(" __rt_array_free_deep\n"), "{name}, pic={pic}\n{asm}");
        });
    }

    /// A finishing frame drains only when something is parked and no outer frame is draining.
    #[test]
    fn finishing_frame_skips_the_drain_when_idle_or_nested() {
        each_target(|name, pic, mut emitter| {
            emit_drain_pending(&mut emitter, 16, "L_test_drained");
            let asm = emitter.output();
            let nested = asm.find("_gc_release_suppressed").unwrap();
            let idle = asm.find(PENDING_SYMBOL).unwrap();
            let call = asm.find("__rt_free_drain").unwrap();
            assert!(nested < idle && idle < call, "{name}, pic={pic}\n{asm}");
            assert!(asm.trim_end().ends_with("L_test_drained:"), "{name}, pic={pic}\n{asm}");
        });
    }
}
