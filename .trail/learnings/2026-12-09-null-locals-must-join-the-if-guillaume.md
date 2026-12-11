---
title: Null locals must join the if fall-through
author: Guillaume
date: 2026-12-09
branch: fix/2696-chain-null-guard
id: l-c812ef61
scope: repo
status: active
src: agent
touches:
  - src/types/checker/inference/expr/conditional_flow.rs
  - tests/error_tests/type_system.rs
---

## Decided
- `snapshot_conditional_flow_inputs` now includes `PhpType::Void` locals. A local initialized to `null` can be assigned another type inside an `if`; without tracking its entry view, the then-branch type leaked into the environment after the statement and the EIR backend failed with `prop_get for receiver PHP type Void`.
- The fall-through now joins with the branch exit (`C|null`), so the read is checked against the union instead of reaching codegen with a `Void` receiver.
- `if ($c === null && $flag) { $c = new C(); }` is covered by the same fix; it no longer crashes the backend.

## Tried and ruled out
- Tracking every local in `snapshot_conditional_flow`: unnecessary. Reassigning an `int`/`array` local to another type is already refused at the assignment (`cannot reassign $x from int to C`), so only the nullable `Void` entry can lose the fall-through.
- Loop-carried null initialization (`while ($flag) { $c = new C(); }`) is a different pre-existing behaviour: loops box the local as `Mixed` (see #562), so it is out of scope here.

## Watch out
- `snapshot_loop_flow` already passes `all_locals = true`; this change only affects statement-level conditionals.
