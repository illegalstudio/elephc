//! Purpose:
//! Preserves compiler integration tests and compatibility imports for Memoir emitters.
//!
//! Called from:
//! - The elephc compiler memory subsystem.
//!
//! Key details:
//! - This code runs in the compiler and emits assembly; it is never a target-program library.

pub use elephc_memoir::gc_mark_stack::*;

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

    /// The worklist helpers exist on every target and grow through the collector's
    /// register-preserving allocator wrapper, never through the PHP heap.
    #[test]
    fn mark_stack_helpers_cover_all_targets() {
        each_target(|name, pic, mut emitter| {
            emit_gc_mark_stack(&mut emitter);
            let asm = emitter.output();
            for label in ["__rt_gc_mark_push:", "__rt_gc_mark_pop:"] {
                assert!(asm.contains(label), "{name}, pic={pic}: missing {label}\n{asm}");
            }
            assert!(asm.contains("__rt_gc_candidate_realloc"), "{name}, pic={pic}\n{asm}");
            assert!(!asm.contains("__rt_heap_alloc\n"), "{name}, pic={pic}: the worklist must stay off the PHP heap");
        });
    }

    /// The release routine frees the libc worklist and zeroes pointer, capacity and count on
    /// every target, so no collection leaves an allocation in the global state.
    #[test]
    fn mark_stack_release_frees_and_resets_the_worklist() {
        each_target(|name, pic, mut emitter| {
            emit_gc_mark_stack(&mut emitter);
            let asm = emitter.output();
            let start = asm.find("__rt_gc_mark_stack_release:").unwrap_or_else(|| panic!("{name}, pic={pic}: no release routine\n{asm}"));
            let body = &asm[start..];
            let free = body.find("free").unwrap_or_else(|| panic!("{name}, pic={pic}: release never calls free\n{body}"));
            for symbol in ["_gc_mark_stack", "_gc_mark_stack_capacity", COUNT_SYMBOL] {
                let reset = body.rfind(symbol).unwrap_or_else(|| panic!("{name}, pic={pic}: {symbol} not reset\n{body}"));
                assert!(free < reset, "{name}, pic={pic}: {symbol} must be reset after the free\n{body}");
            }
        });
    }

    /// A nested marking call enqueues and returns; only the outermost call visits children,
    /// and it clears the active flag after the worklist is empty.
    #[test]
    fn nested_marking_enqueues_and_the_outermost_call_drains() {
        each_target(|name, pic, mut emitter| {
            emit_visit_or_enqueue(&mut emitter);
            let asm = emitter.output();
            let enqueue = asm.find("__rt_gc_mark_push").unwrap();
            let drive = asm.find("__rt_gc_mark_drive:").unwrap();
            let pop = asm.find("__rt_gc_mark_pop").unwrap();
            let done = asm.find("__rt_gc_mark_drive_done:").unwrap();
            assert!(enqueue < drive && drive < pop && pop < done, "{name}, pic={pic}\n{asm}");
            assert_eq!(asm[drive..done].matches("__rt_gc_visit_children").count(), 2, "{name}, pic={pic}\n{asm}");
            assert!(asm[done..].contains(ACTIVE_SYMBOL), "{name}, pic={pic}: the active flag must be cleared\n{asm}");
        });
    }
}
