---
title: Nullable property reads stay after the branch
author: Guillaume
date: 2026-12-09
branch: fix/2699-nullable-property-read
id: l-554e56c1
scope: repo
status: active
src: agent
touches:
  - src/ir_lower/tests/exhaustive.rs
  - src/ir_lower/tests/mod.rs
  - src/ir_lower/tests/property_default_scope.rs
  - src/optimize.rs
  - src/optimize/binding_decisions.rs
  - src/optimize/control/binding_decisions.rs
  - src/optimize/control/dce.rs
  - src/optimize/control/mod.rs
  - src/optimize/tests.rs
  - src/optimize/tests/dce/tail_sinking.rs
---

## Decided
- A property read on a nullable object union (`C|null`) after an `if` must stay after the branch. Tail-sinking copies it into the arm that did not assign the object, where the receiver is `Void`, and property lowering aborts with `prop_get for receiver PHP type Void`.
- DCE refuses that sink when the remaining tail contains a nullable property read. The checker marks the read spans; the post-typecheck optimizer installs them as a required input, like `branch_boxed_store_sites`, so a driver cannot omit the guard.
- Leaving the read after the branch lets it observe the joined nullable type and echo nothing on the null path.

## Tried and ruled out
- Lowering `prop_get` on `Void` as a runtime null read: the instruction result type is the object member's non-null type, so the null result cannot be represented in that slot.
- Rejecting all nullable property reads in the checker: `?C` parameters are valid PHP and already go through the object null guard.

## Watch out
- The fix is stacked on #2698; on main the post-`if` type still leaks the object type.
- A null `?C` parameter property read prints a garbage integer after the warning (pre-existing, tracked in #2702). The local `C|null` join echoes nothing.
