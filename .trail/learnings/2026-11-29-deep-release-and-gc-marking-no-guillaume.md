---
title: Deep release and GC marking no longer recurse on the native stack
author: Guillaume
date: 2026-11-29
branch: worktree-sharded-humming-bunny
cost: { minutes: 159, tokens: 868507 }
touches:
  - docs/internals/memory-model.md
  - docs/internals/the-runtime.md
  - src/codegen/web.rs
  - src/codegen_support/runtime/arrays/array_free_deep.rs
  - src/codegen_support/runtime/arrays/decref_array.rs
  - src/codegen_support/runtime/arrays/decref_hash.rs
  - src/codegen_support/runtime/arrays/decref_mixed.rs
  - src/codegen_support/runtime/arrays/decref_object.rs
  - src/codegen_support/runtime/arrays/deep_cleanup.rs
  - src/codegen_support/runtime/arrays/gc_control.rs
---

## Decided
- A container whose refcount reaches zero near the stack floor is parked, not freed recursively: the four `__rt_decref_*` zero-refcount tails go through `deferred_free::emit_release_or_defer`, and `arrays::deep_cleanup::finish` drains the pending list (`__rt_free_drain`) before it restores `_gc_release_suppressed`. The link lives in the dead container's 32-bit refcount field as a heap offset.
- `_gc_release_suppressed` is now a bit word: bit 0 collector suppression, bit 1 "a draining-capable frame is live on this stack", bit 2 "already draining". It was chosen over a new counter because fiber switches, protected calls and the web reset already save/restore/zero that word per stack. `exceptions::deep_cleanup::Scope::begin` ORs bit 0 instead of storing 1; `__rt_gc_status_protected` normalizes to 0/1.
- `__rt_gc_mark_reachable` is iterative: after setting the reachable bit, a nested call pushes the node on an off-heap worklist (`gc_mark_stack.rs`, libc realloc like the candidate vectors) and the outermost call visits `__rt_gc_visit_children` in a loop.
- `__rt_cleanup_invoke` checks `_stack_limit` on entry and ends in `__rt_stack_overflow`, so shapes that cannot be parked die with the controlled fatal, not SIGSEGV.

## Tried and ruled out
- Parking at the entry of the `*_free_deep` routines: they are also called directly (collector sweep, strtr/unserialize/print_r temporaries) with a non-zero refcount, so the refcount field is not free there. The decref tails are the only place the refcount is provably zero.
- Gating on a new global depth counter: wrong across fiber switches unless every fiber parks it too.
- A fixed side buffer for parked containers: a wide node can park an unbounded number of siblings; the intrusive list has no capacity.

## Watch out
- `array_free_deep.rs` and `mixed_free_deep.rs` carried a stray `CLEANUP.finish(emitter)` (a `Scope::finish` with no matching `begin`) that wrote an uninitialized stack slot into `_gc_release_suppressed` just before `deep_cleanup::finish` restored it. Harmless while the word was only tested for zero; it made the drain check read garbage. Removed.
- `--heap-debug` is quadratic in live blocks (15 s for 2000 nested levels): a heap-debug fixture cannot reach an OS-stack overflow. Release inside a Fiber instead (256 KiB stack, parking after a few hundred levels).
- `gc_collect_cycles()` may return less than the cycle size when the automatic safe-point collection at `unset` already reclaimed it; assert on destructor counts.
- php itself overflows its stack on this shape (~87k levels on macOS arm64 8.5.10, ~75k for objects on 8.6.0): php-src GH-15869, open; PR 21494 was closed over hot-path overhead and for covering arrays only. Cross-check expected output with php at <= 50k levels.
- Still recursive on deep values, not covered here: var_dump/print_r/serialize/loose comparison/clone walks and `__rt_callable_descriptor_release`.
