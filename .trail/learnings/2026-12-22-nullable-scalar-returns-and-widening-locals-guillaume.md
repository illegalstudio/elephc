---
title: Nullable scalar returns and widening locals
author: Guillaume
date: 2026-12-22
branch: wip/checker-refusals
cost: { minutes: 26, tokens: 190747 }
id: l-3b148ea2
scope: repo
status: active
src: agent
touches:
  - "src/types/return_boundary.rs#declared_return_rejects_null"
  - "src/types/checker/stmt_check/assignments/locals.rs#widened_local_type"
---

Accepting `T|null` at a return is limited to scalar declarations (int, float, string, bool and unions of them) because relaxing it for every type broke about twenty existing error tests that pin the static refusal of a nullable object or array return (property hooks among them), so `?W` to `W` stays refused. Error tests that observed narrowing through `return $x;` can no longer do so for scalars: they bind the value to a scalar parameter instead (probe_returns in tests/error_tests.rs), which still refuses `?scalar`. In widened_local_type, TaggedScalar (`?int`) locals and by-reference or typed locals are excluded: a `?int` slot holds null inline, and widening it gave `null--` an int(-1) instead of NULL.
