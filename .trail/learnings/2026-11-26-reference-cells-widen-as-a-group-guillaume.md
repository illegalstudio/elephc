---
title: A store a reference cell cannot hold boxes the whole alias group; the body is walked again
author: Guillaume
date: 2026-11-26
branch: bead-null3
touches:
  - src/types/checker/cell_widening.rs
  - src/types/checker/stmt_check/assignments/locals.rs
  - src/ir_lower/context.rs
  - tests/codegen/binding_rebind.rs
  - tests/error_tests/cell_widening.rs
---

## Decided
- elephc-cdit: a `null`, another scalar or an `int|null` read stored through a `=&` alias, a `static`, a by-reference capture or an element append (`$q[] = $v` on an `array<int>` alias) used to be either `cannot reassign` or, worse, a silent `0` / raw box pointer, because the cell is typed by its first store. The checker now asks for the cell to be boxed `Mixed` (`Checker::request_cell_widening`), publishes `(scope, name) -> Mixed` in `by_ref_local_storage_types` (the map EIR lowering already reads for widened by-ref parameters; `required_static_local_storage_type` reads it too), closes the set over `$a = &$b` pairs and `use (&$x)` capture links (a closure and its enclosing body must agree on one boxed cell), and the body walker walks the body again (function: `resolve_function_signature_cells`, method: the loop in `method_pass`, top level: `check_top_level_program`). Bodies without a `=&`, a `static` or a by-reference capture (`body_has_cell_shapes`) never snapshot or repeat.
- What triggers a request (`cell_store_needs_widening`): the merge refuses the store, a plain scalar of another kind lands on the cell's birth type (a float into an `int` cell), or a `null` lands on a cell that cannot hold one. A store the merge accepts and that keeps the representation (`$t = $t + 1` is `int|float`, `$r += $i`) does not: one-typed groups stay raw (counter test: `tests/error_tests/cell_widening.rs`).
- The measuring type is the cell's BIRTH type (`cell_birth_types`: recorded at `=&`, `static` and capture time), not the environment's view, which loop pre-passes and `+=` drift.
- `--strict-locals` keeps every refusal (`cell_can_widen` is false there).

## Tried and ruled out
- A validator rule "an unboxed store into a boxed Mixed reference-cell slot is an error": the lowering legitimately emits raw StoreLocal into Mixed slots and boxes in the backend (`__elephc_str_replace_count` broke 120 codegen tests), so the operand type cannot tell the miscompile from the normal store. Not done.
- A purely syntactic prescan of the alias group: the stored value's type (`$v` of `int|null`) is only known to the checker's walk.

## Watch out
- The pass that walks again resets the body's environment from a snapshot; a new walker that reuses `with_local_storage_context` must wrap it the same way or its requests are refused (the old error stays, never a wrong value: `cell_widen_walkers == 0`).
- Typed-property references (`$r = &$o->p; $r = null`) are a different mechanism and are not covered here.
