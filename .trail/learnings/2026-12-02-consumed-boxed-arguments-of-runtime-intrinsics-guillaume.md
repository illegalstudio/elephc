---
title: Consumed boxed arguments of runtime intrinsics need their own owner
author: Guillaume
date: 2026-12-02
branch: fix/spl-dll-push-alias
cost: { minutes: 1359, tokens: 7850286 }
touches:
  - docs/php/spl.md
  - src/codegen/lower_inst/method_intrinsics.rs
  - src/types/checker/builtin_spl_classes/containers.rs
  - tests/codegen/spl/classes.rs
  - tests/codegen/spl_unserialize_internal.rs
  - crates/elephc-magician/src/script_cache/file_store.rs
  - crates/elephc-magician/src/script_cache/format_guard.rs
  - ".github/traffic/clones-badge.svg"
  - ".github/traffic/clones.json"
  - benchmark/assets/hot-path-dark.svg
---

## Decided
A runtime helper that consumes a boxed argument (`IntrinsicCall::consumed_mixed_parameters`: SplDoublyLinkedList push/unshift/add/offsetSet, SplQueue enqueue, SplFixedArray offsetSet) needs an owner of its own. `lower_instance_runtime_intrinsic` (src/codegen/lower_inst/method_intrinsics.rs) now emits `__rt_incref` on every consumed operand whose static type is Mixed or a union, before the arguments are materialized. A scalar operand is boxed fresh by `materialize_direct_call_arg_for_param` and needs nothing. The eval bridge already did the same in `emit_consumed_intrinsic_arguments`; the direct call path had no equivalent.
With push correct, the list family's `__unserialize` (containers.rs `dll_unserialize_body`) went back to setIteratorMode, pop everything, push each element, so lists holding arrays and objects unserialize like php. The legacy-parser rebuild and its count check are gone.

## Tried and ruled out
Fixing it in `__rt_spl_dll_push`: the helper cannot tell a fresh box from a borrowed cell, so a copy there would leak every fresh box. The bead's wording (push "keeps the cell instead of copying it") is right for the symptom, but the fix is an extra owner at the call site, not a copy.
The bead's own program (untyped `$l`, `array $a`) printed the right answer here: an untyped receiver goes through the dynamic dispatch path, which does not use the intrinsic lowering. The defect needs a statically typed receiver (`SplDoublyLinkedList $l`, `SplQueue`, `SplStack`, `SplFixedArray`) or `$l[] = $v` on one, and a Mixed operand (a `foreach` value or `$a[$i]` of an `array` parameter, whose elements are Mixed cells).

## Watch out
Before the fix the caller released its owner after the call (`push_call_operand_owner` / `release_local_slot` in the EIR), so the list held a freed cell: the symptom varies with allocator reuse (`30,20,30`, `30,,30`, garbage tags, even a clobbered `$fn` string in the caller), which is why only some elements looked wrong.
Other containers (SplObjectStorage offsetSet, ArrayObject append, SplPriorityQueue insert, heaps) are not intrinsics with consumed parameters and were correct; only SplFixedArray::offsetSet shared the cause.
Unrelated gaps seen on the way, not fixed: `serialize()` of a SplDoublyLinkedList leaks 4 heap blocks; `unserialize('O:8:"stdClass":0:{}')` in a program that never names stdClass segfaults on `json_encode` of the result.
