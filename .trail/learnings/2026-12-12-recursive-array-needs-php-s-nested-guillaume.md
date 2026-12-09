---
title: "Recursive array === needs PHP's nested-dependency guard"
author: Guillaume
date: 2026-12-12
branch: m3-rebase
id: l-5522e2fe
scope: repo
status: active
src: agent
touches:
  - src/codegen_support/runtime/arrays/array_strict_eq.rs
---

PHP marks the two hashtables zend_hash_compare is walking and throws Error('Nesting level too deep - recursive dependency?') when either is met again; it still returns true for $a === $a because the pointer-identity shortcut runs first. elephc's __rt_array_strict_eq had the pointer shortcut and the deep walk but no in-progress set, so two distinct self-referential arrays ($a[] = &$a; $b[] = &$b) recursed through __rt_mixed_strict_eq until the native stack overflowed: exit 139, reproduced outside the console command in two seconds. The fix links each active comparison's two pointers into __rt_array_compare_chain (one 16-byte node in the helper frame, global head in .bss); meeting either operand again enters __rt_array_compare_recursive, which allocates PHP's Error with the static message symbol _array_strict_eq_recursive_msg, publishes _exc_value and enters __rt_throw_current. The throwing path clears the chain head first: the unwinder abandons every native compare frame, so no saved previous-head node can be popped. Normal returns pop the node; the pointer-identity path never pushes. Tests: tests/codegen/array_references.rs::test_strict_equality_on_two_recursive_arrays_raises_php_error runs the caught Error and two later comparisons; array_strict_eq.rs's emitter test pins the chain, the true_unmarked path and the message symbol on macos-aarch64, linux-aarch64, ios-arm64, ios-sim-arm64 and linux-x86_64. Fix 747432dd46. Measured divergence left open in elephc-xfen: loose == on the same pair returns false instead of throwing.
