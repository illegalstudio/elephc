---
title: Host ABI v4 contract crate and generation handles
author: Guillaume
date: 2026-12-07
branch: feat/host-abi-v4-scaffolding
touches:
  - src/exports/abi.rs
---

## Decided
- The v4 public contract lives in crates/elephc-host-abi (no_std, dependency-free): frozen 16-byte Value, public tags/statuses/features, LAYOUT_HASH (0xe4106603bd2d127d), packed Handle and HandleTable.
- Handle packs 16-bit context | 24-bit slot | 24-bit generation. Context 0 and generation 0 are invalid; the table has 4096 slots and bumps the generation on reuse, so stale handles are rejected.
- v4 C/Rust scaffolding renderers live in src/exports/abi.rs and compile both generated artifacts in tests. They are NOT wired to --emit-abi 4 yet; v3 output is unchanged.
- Beads: .3 closed, .4 handle-table slice delivered; strings/arrays/runtime FFI remain.

## Tried and ruled out
- Using Vec in no_std crate tests: std is not linked, so the exhaustion test uses a fixed [Handle; 4096] array.
- Reading self.free_head after slot_mut() in release: the mutable borrow conflicts; capture free_head before borrowing the slot.
- Emitting the v4 lifecycle symbols in assembly now: the library still reports ABI 3 and has no value functions, so declaring them would be a false capability. They stay renderer-only until --emit-abi 4 is wired.

## Watch out
- Changing the Value layout, tags or statuses changes LAYOUT_HASH; update the snapshot test and the rendered headers together.
- HandleTable is 4096 * 24 B (~96 KB); put it in the context core, not on a hot stack path.
- The trail check lexical conflicts on the new crate/doc are false positives: the comments name rejected designs (raw pointer payloads, internal tags) and share ABI vocabulary.
