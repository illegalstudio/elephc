---
title: "A class-typed receiver can still be null, so the property-read null guard is only dropped for $this"
author: Guillaume
date: 2026-12-22
branch: worktree-wobbly-giggling-wilkes
cost: { minutes: 150, tokens: 758086 }
id: l-2adc11c2
scope: repo
status: active
src: agent
touches:
  - src/codegen/lower_inst/objects/known_property_reads.rs
  - tests/codegen/optimizer.rs
  - tests/codegen/optimizer/this_property_reads.rs
  - src/codegen_support/abi/immediate.rs
  - src/codegen_support/abi/tests.rs
  - src/codegen_support/abi/tests/int_immediates.rs
  - src/codegen_support/abi/values.rs
  - src/linker/inhouse/encode.rs
  - src/linker/inhouse/mod.rs
  - src/linker/mod.rs
---

## Decided
- The null-receiver guard on a property read is skipped only when the receiver is the method's own `$this`. A value typed as a class is not proof it is non-null.
- AArch64 integer constants are loaded with the shortest sequence (single wide move, bitmask `mov`, or the shorter `movz`/`movn` chain). The rematerialization cost model uses the same plan, so the two cannot drift.

## Tried and ruled out
- Dropping the guard for any non-nullable class type: a missed array element read of an object-typed array yields the in-band null sentinel in a class-typed value, and the guard is what turns that into php's warning plus null.
- Blaming the checked addition for the slow `$s += $p->x + $i` loop: the same loop without the property read runs at 0.10 s against 0.33 s. The property read itself is the cost, because it may throw and that keeps the loop off the raw integer loop copy.

## Watch out
- A closure's `$this` is a boxed `Mixed`, never an object type, so it keeps its guarded path. An inlined method body renames the callee's locals, so its receiver is the caller's value and is not treated as `$this`.
- Typed-parameter receivers still carry the guard; removing it needs provenance (slot never reassigned, entry guard proven), not the type.
- A float binop on x86_64 must not write its result home before reading the right operand when both share a register; that case computes in the scratch register.

In the code:
- `lower_prop_get`, `lower_prop_initialized` in src/codegen/lower_inst/objects/known_property_reads.rs; `object_is_this_receiver` in property_stores.rs
- `aarch64_int_load_plan`, `int_materialization_cost` in src/codegen_support/abi/immediate.rs
- `lower_float_binop` in src/codegen/lower_inst/floats.rs
- Sentinels: NULL_SENTINEL 0x7ffffffffffffffe (one bitmask mov), uninitialized 0x7ffffffffffffffd (movn + movk)
