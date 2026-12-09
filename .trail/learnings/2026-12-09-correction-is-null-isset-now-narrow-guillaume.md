---
title: "Correction: is_null/!isset now narrow"
author: Guillaume
date: 2026-12-09
branch: fix/null-local-narrowing
id: l-e8e748a8
scope: repo
status: active
src: agent
---

## Decided
- This supersedes the "Letting `is_null($c)` / `!isset($c)` use the join" item in `2026-12-09-exactly-null-narrowing-boundaries-after-review-guillaume.md`. Commit `94db44e5b7` accepts both spellings, folds the predicate in the AST optimizer, and prunes a null guard on an initialized exactly-null plain local in EIR lowering.
- The "a null value returned by a function still needs the EIR join" watch-out in `2026-12-09-null-arm-guards-is-null-and-guillaume.md` is also resolved: `null_guard_condition_truth` prunes from the local's `Void` type, and the codegen test covers `$c = nullFromCall();`.
- Static `is_null`/`!isset` are covered: the constructor runs once across calls (the optimizer does not fold the static declaration's null fact).

## Watch out
- Namespaced user `is_null` is not folded or pruned; the name does not match the builtin. A call to `App\is_null` stays a real call (it may still hit the separate #2696 join bug on this branch).
- The reference-alias program `$r = &$c; $r = new C(); if (is_null($c))` miscompiles on main too (the alias store does not reach the source cell); it is not caused by this pruning.
