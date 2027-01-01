---
title: Hash writes probe past tombstones and compact saturated tables
author: Guillaume
date: 2026-11-29
branch: fix/security-audit-hardening
cost: { minutes: 178, tokens: 443488 }
touches:
  - docs/internals/the-runtime.md
  - src/codegen_support/runtime/arrays/hash_grow.rs
  - src/codegen_support/runtime/arrays/hash_insert_owned.rs
  - src/codegen_support/runtime/arrays/hash_set.rs
  - tests/codegen/arrays/assoc.rs
  - docs/php/operators.md
  - src/codegen/web.rs
  - src/codegen_support/runtime/arrays/array_strict_eq.rs
  - src/codegen_support/runtime/compare/mixed_loose_eq.rs
  - src/codegen_support/runtime/compare/mod.rs
---

## Decided
- `__rt_hash_set` no longer inserts at the first tombstone: a tombstone advances the probe, only an empty slot (or a full walk) proves the key absent, and the key then takes the first non-live slot of its chain. The chain start is recovered as `current index - probe count` (plus capacity when negative), so no frame slot and no second hash are needed.
- A walk of min(256, max(8, capacity / 4)) slots whose chosen slot is a tombstone triggers `__rt_hash_compact`: the body of `__rt_hash_grow_owned` with the capacity kept. The write restarts from the hash; a compacted table has no tombstone, so it cannot compact twice.
- x86_64 gained a probe counter in `[rbp - 96]`; before, a table without an empty slot looped forever.

## Tried and ruled out
- Porting commit 562783af1c as is: it kept the first tombstone in `[sp, #56]`, which main now uses for the selected shared-payload mode.
- Probing past tombstones without compaction: correct, but a queue (append at the tail, unset the head) went from 0.22 s to 2.3 s for 300k operations, because a steady live count never grows the table and tombstones fill every slot.
- A tombstone counter in the hash header: all eight words are taken (count, capacity, value metadata, head, tail, entries, pins, next index).
- A threshold of capacity / 4 with no ceiling: a table with millions of slots would tolerate chains of tens of thousands of slots before compacting.

## Watch out
- `__rt_hash_insert_owned` still writes into the first non-live slot; that is only correct because every caller fills a fresh table.
- `__rt_hash_get` and `__rt_hash_unset` misses still walk tombstones until the next write compacts the table (1M misses on a half-deleted 50k table: 0.93 s vs php 0.11 s).
- The shared rebuild entry needs `label_shared`, not `label`: macOS dead-strip rejects a plain label referenced across atoms.
- Measured after the fix, 300k-1M operations: queue 0.23 s (php 0.08), 100k-entry cache churn 1.79 s (php 0.63).
