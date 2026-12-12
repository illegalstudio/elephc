---
title: Runtime safety net for untyped property slots in unserialize
author: Guillaume
date: 2026-12-03
branch: fix/unserialize-untyped-slot
cost: { minutes: 1941, tokens: 9707200 }
touches:
  - docs/internals/memory-model.md
  - docs/internals/the-type-checker.md
  - src/codegen_support/runtime/data/user.rs
  - src/codegen_support/runtime/system/unserialize/storage_aarch64.rs
  - src/codegen_support/runtime/system/unserialize/storage_x86_64.rs
  - docs/php/classes.md
  - docs/php/types.md
  - src/types/checker/driver/init.rs
  - src/types/checker/mod.rs
  - src/types/checker/schema/property_default_selectors.rs
---

## Decided
__rt_obj_store_prop now refuses, with the declared-type TypeError, a parsed value an untyped slot with a concrete inferred type cannot hold. untyped_slot_accepted_mask (runtime/data/user.rs) derives the safe tags from the storage type: int->int, float->float (no int widening), bool, string, array only when elements are boxed mixed, object->object|null, Void->null only, Mixed/union/?int->all. The null-only early drop in storage_*.rs now ignores only a parsed null. It is an internal invariant check documented in docs/internals/memory-model.md, not a php incompatibility.
## Tried and ruled out
No PHP program reaches it today: every program that can unserialize types untyped properties Mixed, and a runtime-built function name is not compilable. Verified by disabling the widening with a temporary env switch (not committed): every wrong-tag cell raised TypeError with a clean heap. The committed tests are lib/asm level.
## Watch out
Any new hydration path that bypasses the checker walk must either be added to it or rely on this mask; the mask is the last line before a string address is read as an int.
