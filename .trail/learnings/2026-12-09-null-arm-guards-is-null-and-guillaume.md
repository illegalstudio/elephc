---
title: "Null-arm guards is_null and !isset narrow through optimizer folding"
author: Guillaume
date: 2026-12-09
branch: fix/null-local-narrowing
id: l-0cce9454
scope: repo
status: active
src: agent
touches:
  - src/optimize/fold/expr.rs
  - src/optimize/propagate/expr.rs
  - src/optimize/propagate/signatures.rs
  - src/types/checker/stmt_check/narrowing/conditions.rs
  - tests/codegen/types/narrowing.rs
---

## Decided
- `null_guard_then_is_null` also accepts `is_null($x)` and `!isset($x)`: their true branch is the null arm for a local that is exactly null, so the exactly-null join may take the then-branch type.
- The AST optimizer must remove the dead fall-through, or the EIR backend lowers a `prop_get` on a `Void` receiver. `propagate_expr` now lets a known scalar into `is_null`/`isset` of a plain local, and `fold_expr` folds the predicate over scalar literals.
- `function_by_ref_params("isset")` returns an empty signature: `isset` is a language construct that reads its arguments, and the unknown-callee path was invalidating the argument's constant fact.
- The strict `=== null` spelling keeps the checker-only join; the EIR-visible fold is what makes the other spellings lower.

## Tried and ruled out
- Extending DCE guard evaluation (`known_condition_value_base`) for `is_null`/`isset`: DCE guard facts come from conditions, not assignments, so a `$x = null` statement never recorded the fact.
- Letting EIR lower a `prop_get` on `Void` as a runtime error: it would hide the checker/EIR disagreement that #2696 exposed; the dead path should be removed before lowering instead.

## Watch out
- The fold only covers side-effect-free scalar literals. Do not fold array/object literals: their elements may contain calls.
- A null value returned by a function is not a scalar literal, so that variant still needs the EIR join; track it separately if it surfaces.
