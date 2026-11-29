---
title: "Correction: which deep-value walks still overflow after the deep-release fix"
author: Guillaume
date: 2026-11-29
branch: worktree-sharded-humming-bunny
cost: { minutes: 2, tokens: 7469 }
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
- Measured on the patched build at 50000 nested levels, replacing the unverified list in the 2026-11-29 deep-release learning: only `===` still dies with SIGSEGV. `==` returns false where php raises "Nesting level too deep". `var_export` ends in the controlled call-stack fatal. `serialize`, `json_encode`, copy-on-write and `array_walk_recursive` survive. `print_r` / `var_dump` exhaust memory on their indentation, which is quadratic in depth.

## Watch out
- php is not a clean oracle at this depth: it segfaults on `print_r` and `var_export`, and fatals on `serialize`, `==` and `array_walk_recursive`. Tracked as beads elephc-9w1p.2.
