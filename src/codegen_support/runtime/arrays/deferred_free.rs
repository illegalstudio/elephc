//! Purpose:
//! Keeps the release of deeply nested arrays, hashes, objects, and Mixed cells off the native
//! stack. A container whose last owner disappears while the stack is nearly exhausted is parked
//! on a pending list instead of being freed recursively, and the enclosing deep-cleanup frame
//! frees the parked containers one at a time in a loop.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//! - The four `__rt_decref_*` helpers, at their refcount-reached-zero exit.
//! - `crate::codegen_support::runtime::arrays::deep_cleanup::finish()` for the drain.
//!
//! Key details:
//! - Releasing `$a = [$a]` nested N times used to need one deep-free frame plus one protected
//!   cleanup frame per level, about 500 bytes each, so 20k levels overflowed an 8 MiB stack.
//! - A parked container is dead (refcount zero), so its 32-bit refcount field carries the link:
//!   the heap offset of the next parked container, zero for the end of the list. The heap is at
//!   most 1 GiB, and offset zero is a block header, never a payload.
//! - Only a release that runs beneath a deep-cleanup frame is parked, because that frame is
//!   what drains the list. `_gc_release_suppressed` records it per stack: bit 1 means such a
//!   frame is live, bit 2 means it is already draining. Both travel with the flag through
//!   fiber switches and protected calls, which save and restore the whole word.
//! - Parking changes when a destructor runs only once the stack is within the low-stack
//!   margin; a linear chain keeps PHP's head-to-tail order because each parent drains its
//!   child before returning.

use crate::codegen_support::runtime::STACK_LIMIT_SYMBOL;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Head of the list of dead containers waiting for an enclosing cleanup frame to free them.
pub(crate) const PENDING_SYMBOL: &str = "_free_pending";

/// Collector-suppression word that also carries the two deferred-release bits.
const SUPPRESSION_SYMBOL: &str = "_gc_release_suppressed";

/// Value a draining-capable deep-cleanup frame ORs into the suppression word:
/// bit 0 suppresses the collector, bit 1 says a frame that drains the pending list is live.
pub(in crate::codegen_support::runtime) const DRAINER_FRAME_BITS: i64 = 3;

/// Bit index of "a draining-capable frame is live on this stack".
const DRAINER_BIT_INDEX: u32 = 1;

/// Bit index of "a frame on this stack is already draining the pending list".
const DRAINING_BIT_INDEX: u32 = 2;

/// Distance above `_stack_limit` at which a release starts parking instead of recursing.
///
/// One nesting level costs about 500 bytes, and a destructor reached from the last
/// non-parked level still needs room for its own frames before the call-stack guard fires,
/// so the margin is generous: 64 KiB, under 1% of a default stack and a quarter of the
/// 256 KiB coroutine stack.
const LOW_STACK_MARGIN_BYTES: i64 = 64 * 1024;

/// Emits the tail of a `__rt_decref_*` helper for a container whose refcount just reached zero.
///
/// Jumps to `free_label` (the container's deep-free routine) in the ordinary case. When a
/// draining-capable frame is live and the stack pointer is within the low-stack margin of
/// the published floor, jumps to `__rt_free_defer` instead. The container pointer stays in
/// the native unary register (`x0` / `rax`) either way.
pub(in crate::codegen_support::runtime) fn emit_release_or_defer(
    emitter: &mut Emitter,
    free_label: &str,
) {
    let direct = format!("{free_label}_direct");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x10", SUPPRESSION_SYMBOL, 0);
            emitter.instruction(&format!("tbz x10, #{DRAINER_BIT_INDEX}, {direct}")); // no enclosing frame would drain a parked container
            abi::emit_load_symbol_to_reg(emitter, "x10", STACK_LIMIT_SYMBOL, 0);
            emitter.instruction(&format!("cbz x10, {direct}"));                 // an unknown stack floor keeps the ordinary recursive release
            emitter.instruction(&format!("add x10, x10, #{}, lsl #12", LOW_STACK_MARGIN_BYTES >> 12)); // floor plus the low-stack margin
            emitter.instruction("cmp sp, x10");                                 // is there still room to recurse into this container?
            emitter.instruction(&format!("b.hs {direct}"));                     // plenty of stack — free it now, in PHP's order
            emitter.instruction("b __rt_free_defer");                           // nearly out of stack — park it for the enclosing frame
            emitter.label(&direct);
            emitter.instruction(&format!("b {free_label}"));                    // tail-call the container's deep-free routine
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", SUPPRESSION_SYMBOL, 0);
            emitter.instruction(&format!("test r10, {}", 1 << DRAINER_BIT_INDEX)); // is a frame that drains parked containers live on this stack?
            emitter.instruction(&format!("jz {direct}"));                       // no enclosing frame would drain a parked container
            abi::emit_load_symbol_to_reg(emitter, "r10", STACK_LIMIT_SYMBOL, 0);
            emitter.instruction("test r10, r10");                               // was a stack floor published for this context?
            emitter.instruction(&format!("jz {direct}"));                       // an unknown stack floor keeps the ordinary recursive release
            emitter.instruction(&format!("add r10, {LOW_STACK_MARGIN_BYTES}")); // floor plus the low-stack margin
            emitter.instruction("cmp rsp, r10");                                // is there still room to recurse into this container?
            emitter.instruction(&format!("jae {direct}"));                      // plenty of stack — free it now, in PHP's order
            emitter.instruction("jmp __rt_free_defer");                         // nearly out of stack — park it for the enclosing frame
            emitter.label(&direct);
            emitter.instruction(&format!("jmp {free_label}"));                  // tail-call the container's deep-free routine
        }
    }
}

/// Emits the drain check that ends a draining-capable deep-cleanup frame.
///
/// Calls `__rt_free_drain` with the address of this frame's pending-Throwable slot when
/// containers are parked and no frame further up this stack is already draining them.
/// `skip_label` must be unique to the enclosing routine.
pub(in crate::codegen_support::runtime) fn emit_drain_pending(
    emitter: &mut Emitter,
    pending_offset: usize,
    skip_label: &str,
) {
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x11", SUPPRESSION_SYMBOL, 0);
            emitter.instruction(&format!("tbnz x11, #{DRAINING_BIT_INDEX}, {skip_label}")); // an outer frame's loop already owns the pending list
            abi::emit_load_symbol_to_reg(emitter, "x11", PENDING_SYMBOL, 0);
            emitter.instruction(&format!("cbz x11, {skip_label}"));             // nothing was parked beneath this frame
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", SUPPRESSION_SYMBOL, 0);
            emitter.instruction(&format!("test r10, {}", 1 << DRAINING_BIT_INDEX)); // is an outer frame already draining the pending list?
            emitter.instruction(&format!("jnz {skip_label}"));                  // an outer frame's loop already owns the pending list
            abi::emit_load_symbol_to_reg(emitter, "r10", PENDING_SYMBOL, 0);
            emitter.instruction("test r10, r10");                               // was any container parked beneath this frame?
            emitter.instruction(&format!("jz {skip_label}"));                   // nothing was parked beneath this frame
        }
    }
    abi::emit_frame_slot_address(emitter, arg0, pending_offset);
    abi::emit_call_label(emitter, "__rt_free_drain");
    emitter.label(skip_label);
}

/// Emits `__rt_free_defer`, `__rt_free_deferred_dispatch`, and `__rt_free_drain`.
pub fn emit_deferred_free(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: deferred_free (stack-bounded deep release) ---");
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_defer_aarch64(emitter);
            emit_dispatch_aarch64(emitter);
            emit_drain_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_defer_x86_64(emitter);
            emit_dispatch_x86_64(emitter);
            emit_drain_x86_64(emitter);
        }
    }
}

/// AArch64 `__rt_free_defer`: pushes the dead container in `x0` onto the pending list.
///
/// Leaf routine; clobbers x9, x11, and x12 only. The container's refcount field receives the
/// previous head as a heap offset, and the container itself is left untouched.
fn emit_defer_aarch64(emitter: &mut Emitter) {
    emitter.label_global("__rt_free_defer");
    abi::emit_load_symbol_to_reg(emitter, "x11", PENDING_SYMBOL, 0);
    emitter.instruction("cbz x11, __rt_free_defer_link");                       // an empty list links to offset zero, the end marker
    abi::emit_symbol_address(emitter, "x12", "_heap_buf");
    emitter.instruction("sub x11, x11, x12");                                   // previous head as a 32-bit heap offset
    emitter.label("__rt_free_defer_link");
    emitter.instruction("str w11, [x0, #-12]");                                 // the dead container's refcount field carries the link
    abi::emit_store_reg_to_symbol(emitter, "x0", PENDING_SYMBOL, 0);
    emitter.instruction("ret");                                                 // the releasing owner continues; the container is freed later
}

/// x86_64 `__rt_free_defer`: pushes the dead container in `rax` onto the pending list.
///
/// Leaf routine; clobbers r10 and r11 only.
fn emit_defer_x86_64(emitter: &mut Emitter) {
    emitter.label_global("__rt_free_defer");
    abi::emit_load_symbol_to_reg(emitter, "r10", PENDING_SYMBOL, 0);
    emitter.instruction("test r10, r10");                                       // is the pending list empty?
    emitter.instruction("jz __rt_free_defer_link");                             // an empty list links to offset zero, the end marker
    abi::emit_symbol_address(emitter, "r11", "_heap_buf");
    emitter.instruction("sub r10, r11");                                        // previous head as a 32-bit heap offset
    emitter.label("__rt_free_defer_link");
    emitter.instruction("mov DWORD PTR [rax - 12], r10d");                      // the dead container's refcount field carries the link
    abi::emit_store_reg_to_symbol(emitter, "rax", PENDING_SYMBOL, 0);
    emitter.instruction("ret");                                                 // the releasing owner continues; the container is freed later
}

/// AArch64 `__rt_free_deferred_dispatch`: frees the parked container in `x0` by heap kind.
///
/// Tail-calls the deep-free routine directly, so a container the drain loop pops is never
/// parked again by the low-stack check in its `__rt_decref_*` helper.
fn emit_dispatch_aarch64(emitter: &mut Emitter) {
    emitter.label_global("__rt_free_deferred_dispatch");
    emitter.instruction("ldr x11, [x0, #-8]");                                  // load the kind word from the heap header
    emitter.instruction("and x11, x11, #0xff");                                 // keep only the low-byte heap kind tag
    emitter.instruction("cmp x11, #2");                                         // indexed array?
    emitter.instruction("b.eq __rt_free_deferred_dispatch_array");              // free it through the indexed-array walker
    emitter.instruction("cmp x11, #3");                                         // associative array?
    emitter.instruction("b.eq __rt_free_deferred_dispatch_hash");               // free it through the hash walker
    emitter.instruction("cmp x11, #5");                                         // boxed Mixed cell?
    emitter.instruction("b.eq __rt_free_deferred_dispatch_mixed");              // free it through the Mixed walker
    emitter.instruction("cmp x11, #4");                                         // object instance?
    emitter.instruction("b.eq __rt_free_deferred_dispatch_object");             // free it through the object walker
    emitter.instruction("cmp x11, #6");                                         // throwable object?
    emitter.instruction("b.eq __rt_free_deferred_dispatch_object");             // throwables share the object walker
    emitter.instruction("ret");                                                 // no other kind is ever parked
    emitter.label("__rt_free_deferred_dispatch_array");
    emitter.instruction("b __rt_array_free_deep");                              // tail-call the indexed-array deep free
    emitter.label("__rt_free_deferred_dispatch_hash");
    emitter.instruction("b __rt_hash_free_deep");                               // tail-call the hash deep free
    emitter.label("__rt_free_deferred_dispatch_mixed");
    emitter.instruction("b __rt_mixed_free_deep");                              // tail-call the Mixed deep free
    emitter.label("__rt_free_deferred_dispatch_object");
    emitter.instruction("b __rt_object_free_deep");                             // tail-call the object deep free
}

/// x86_64 `__rt_free_deferred_dispatch`: frees the parked container in `rax` by heap kind.
///
/// `__rt_cleanup_invoke` provides the payload in both `rax` and `rdi`; only r10 is clobbered
/// here, so either convention reaches the deep-free routine intact.
fn emit_dispatch_x86_64(emitter: &mut Emitter) {
    emitter.label_global("__rt_free_deferred_dispatch");
    emitter.instruction("mov r10, QWORD PTR [rax - 8]");                        // load the kind word from the heap header
    emitter.instruction("and r10d, 0xff");                                      // keep only the low-byte heap kind tag
    emitter.instruction("cmp r10d, 2");                                         // indexed array?
    emitter.instruction("je __rt_array_free_deep");                             // free it through the indexed-array walker
    emitter.instruction("cmp r10d, 3");                                         // associative array?
    emitter.instruction("je __rt_hash_free_deep");                              // free it through the hash walker
    emitter.instruction("cmp r10d, 5");                                         // boxed Mixed cell?
    emitter.instruction("je __rt_mixed_free_deep");                             // free it through the Mixed walker
    emitter.instruction("cmp r10d, 4");                                         // object instance?
    emitter.instruction("je __rt_object_free_deep");                            // free it through the object walker
    emitter.instruction("cmp r10d, 6");                                         // throwable object?
    emitter.instruction("je __rt_object_free_deep");                            // throwables share the object walker
    emitter.instruction("ret");                                                 // no other kind is ever parked
}

/// Frame size of `__rt_free_drain`: two 8-byte slots plus the 16-byte frame footer.
const DRAIN_FRAME: usize = 32;

/// Frame slot holding the caller's pending-Throwable slot address.
const DRAIN_PENDING_SLOT: usize = 8;

/// Frame slot holding the suppression word to restore when the loop ends.
const DRAIN_SUPPRESSION_SLOT: usize = 16;

/// AArch64 `__rt_free_drain`: frees every parked container, in constant stack depth.
///
/// Input: `x0` = address of the calling frame's pending-Throwable slot, which collects any
/// exception a parked container's destructor throws exactly as it does for a direct child.
/// Containers parked while the loop runs are appended to the same list and freed by the
/// same loop, so the stack never grows with the nesting depth.
fn emit_drain_aarch64(emitter: &mut Emitter) {
    emitter.label_global("__rt_free_drain");
    abi::emit_frame_prologue(emitter, DRAIN_FRAME);
    abi::store_at_offset(emitter, "x0", DRAIN_PENDING_SLOT);
    abi::emit_load_symbol_to_reg(emitter, "x11", SUPPRESSION_SYMBOL, 0);
    abi::store_at_offset(emitter, "x11", DRAIN_SUPPRESSION_SLOT);
    emitter.instruction(&format!("orr x11, x11, #{}", 1 << DRAINING_BIT_INDEX)); // nested frames must leave the pending list to this loop
    abi::emit_store_reg_to_symbol(emitter, "x11", SUPPRESSION_SYMBOL, 0);

    emitter.label("__rt_free_drain_loop");
    abi::emit_load_symbol_to_reg(emitter, "x1", PENDING_SYMBOL, 0);
    emitter.instruction("cbz x1, __rt_free_drain_done");                        // every parked container has been freed
    emitter.instruction("ldr w11, [x1, #-12]");                                 // link to the next parked container, as a heap offset
    emitter.instruction("str wzr, [x1, #-12]");                                 // restore the dead container's zero refcount
    emitter.instruction("cbz x11, __rt_free_drain_unlinked");                   // offset zero ends the list
    abi::emit_symbol_address(emitter, "x12", "_heap_buf");
    emitter.instruction("add x11, x12, x11");                                   // turn the heap offset back into a pointer
    emitter.label("__rt_free_drain_unlinked");
    abi::emit_store_reg_to_symbol(emitter, "x11", PENDING_SYMBOL, 0);
    abi::emit_symbol_address(emitter, "x0", "__rt_free_deferred_dispatch");
    abi::load_at_offset(emitter, "x2", DRAIN_PENDING_SLOT);
    emitter.instruction("bl __rt_cleanup_invoke");                              // free it behind the same exception boundary a direct child gets
    emitter.instruction("b __rt_free_drain_loop");                              // its own children may have been parked meanwhile

    emitter.label("__rt_free_drain_done");
    abi::load_at_offset(emitter, "x11", DRAIN_SUPPRESSION_SLOT);
    abi::emit_store_reg_to_symbol(emitter, "x11", SUPPRESSION_SYMBOL, 0);
    abi::emit_frame_restore(emitter, DRAIN_FRAME);
    emitter.instruction("ret");                                                 // back to the finishing deep-cleanup frame
}

/// x86_64 `__rt_free_drain`: frees every parked container, in constant stack depth.
///
/// Input: `rdi` = address of the calling frame's pending-Throwable slot. The frame keeps
/// `rsp` 16-byte aligned at the `__rt_cleanup_invoke` call, as System V requires.
fn emit_drain_x86_64(emitter: &mut Emitter) {
    emitter.label_global("__rt_free_drain");
    abi::emit_frame_prologue(emitter, DRAIN_FRAME);
    abi::store_at_offset(emitter, "rdi", DRAIN_PENDING_SLOT);
    abi::emit_load_symbol_to_reg(emitter, "r10", SUPPRESSION_SYMBOL, 0);
    abi::store_at_offset(emitter, "r10", DRAIN_SUPPRESSION_SLOT);
    emitter.instruction(&format!("or r10, {}", 1 << DRAINING_BIT_INDEX));       // nested frames must leave the pending list to this loop
    abi::emit_store_reg_to_symbol(emitter, "r10", SUPPRESSION_SYMBOL, 0);

    emitter.label("__rt_free_drain_loop");
    abi::emit_load_symbol_to_reg(emitter, "rsi", PENDING_SYMBOL, 0);
    emitter.instruction("test rsi, rsi");                                       // is any container still parked?
    emitter.instruction("jz __rt_free_drain_done");                             // every parked container has been freed
    emitter.instruction("mov r10d, DWORD PTR [rsi - 12]");                      // link to the next parked container, as a heap offset
    emitter.instruction("mov DWORD PTR [rsi - 12], 0");                         // restore the dead container's zero refcount
    emitter.instruction("test r10, r10");                                       // does the list end here?
    emitter.instruction("jz __rt_free_drain_unlinked");                         // offset zero ends the list
    abi::emit_symbol_address(emitter, "r11", "_heap_buf");
    emitter.instruction("add r10, r11");                                        // turn the heap offset back into a pointer
    emitter.label("__rt_free_drain_unlinked");
    abi::emit_store_reg_to_symbol(emitter, "r10", PENDING_SYMBOL, 0);
    abi::emit_symbol_address(emitter, "rdi", "__rt_free_deferred_dispatch");
    abi::load_at_offset(emitter, "rdx", DRAIN_PENDING_SLOT);
    emitter.instruction("call __rt_cleanup_invoke");                            // free it behind the same exception boundary a direct child gets
    emitter.instruction("jmp __rt_free_drain_loop");                            // its own children may have been parked meanwhile

    emitter.label("__rt_free_drain_done");
    abi::load_at_offset(emitter, "r10", DRAIN_SUPPRESSION_SLOT);
    abi::emit_store_reg_to_symbol(emitter, "r10", SUPPRESSION_SYMBOL, 0);
    abi::emit_frame_restore(emitter, DRAIN_FRAME);
    emitter.instruction("ret");                                                 // back to the finishing deep-cleanup frame
}

#[cfg(test)]
mod tests {
    use super::*;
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
            let frame = asm.find(SUPPRESSION_SYMBOL).unwrap();
            let floor = asm.find(STACK_LIMIT_SYMBOL).unwrap();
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
            let nested = asm.find(SUPPRESSION_SYMBOL).unwrap();
            let idle = asm.find(PENDING_SYMBOL).unwrap();
            let call = asm.find("__rt_free_drain").unwrap();
            assert!(nested < idle && idle < call, "{name}, pic={pic}\n{asm}");
            assert!(asm.trim_end().ends_with("L_test_drained:"), "{name}, pic={pic}\n{asm}");
        });
    }
}
