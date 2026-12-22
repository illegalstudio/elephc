---
title: A counter used as a write key can be unboxed only if the write keeps the sparse-safe writer
author: Guillaume
date: 2026-12-22
branch: wip/counter-array-write
id: l-0900f66f
scope: repo
status: active
src: agent
touches:
  - docs/internals/the-ir.md
  - docs/internals/the-runtime.md
  - src/codegen/lower_inst/arrays.rs
  - src/codegen_support/runtime/arrays/array_set_mixed_key.rs
  - src/ir_lower/context.rs
  - src/ir_lower/expr/numeric_binary.rs
  - src/ir_lower/numeric_storage.rs
  - src/ir_lower/stmt/array_write_core.rs
  - src/ir_passes/bounded_mixed_counter.rs
  - src/ir_passes/bounded_mixed_counter/storage.rs
---

## Decided
Unboxed counter keys go to the writer that promotes on a skipped or negative key, with a raw-integer entry, and never to the plain packed store.

## Tried and ruled out
Only letting the counter become a raw integer compiled wrong output: a loop counting down below zero wrote [0..9] where PHP keeps a keyed array, because the packed store zero-fills gaps. The checker types a counter int|float, so the boxed key was what had selected the safe writer.

## Watch out
Unboxing a counter also changes how expressions around it lower: `$a[$i] + $i` turned into boxed dispatch (several times more instructions) until the nullable element was narrowed to int, and checked arithmetic reading the counter has to count as a plain value use.
In the code: `raw_key_write` in src/ir_passes/bounded_mixed_counter.rs, `unboxed_counter_bindings` in src/ir_lower/stmt/array_write_core.rs.
