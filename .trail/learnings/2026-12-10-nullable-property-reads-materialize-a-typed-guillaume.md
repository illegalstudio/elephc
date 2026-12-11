---
title: Nullable property reads materialize a typed null
author: Guillaume
date: 2026-12-10
branch: fix/2702-nullable-param-property-read
id: l-ef9776d3
scope: repo
status: active
src: agent
touches:
  - src/codegen/lower_inst/objects/mixed_property_reads.rs
  - tests/codegen/types/nullable_fallback_flow.rs
---

## Decided
- The null arm of a nullable object property read must use the instruction's result type. A `TaggedScalar` result (`int|null`, `?int`) needs the tagged null sentinel; `Mixed`/`Union` needs a boxed null; strings, floats and pointers use their typed fallbacks. `emit_array_get_null_fallback` is the shared materializer.
- Both nullable property-read paths (`lower_nullable_prop_get_with_warning` and the dynamic sibling) had the boxed-null arm.
## Tried and ruled out
- Materializing a boxed Mixed null for a TaggedScalar result: `echo` then reads the heap pointer as the scalar payload and prints a garbage integer (#2702).
## Watch out
- `emit_boxed_null` is only correct when the result representation is Mixed/Union; the property's declared nullable type decides the fallback.
