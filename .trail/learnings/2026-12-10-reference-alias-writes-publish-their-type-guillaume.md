---
title: Reference alias writes publish their type to the source
author: Guillaume
date: 2026-12-10
branch: fix/2700-reference-alias-write
id: l-b5a50b8b
scope: repo
status: active
src: agent
touches:
  - src/ir/builder.rs
  - src/ir_lower/context.rs
  - src/ir_lower/stmt/local_assignments.rs
  - src/types/checker/driver/init.rs
  - src/types/checker/mod.rs
  - src/types/checker/stmt_check/assignments/locals.rs
  - tests/codegen/references.rs
  - tests/codegen/types/nullable_fallback_flow.rs
  - tests/error_tests/type_system.rs
---

## Decided
- An explicit `$r = &$c` creates an alias group in the checker and in EIR lowering. A store through either name publishes the assigned type to every member, so `$c` no longer keeps its pre-alias `null` type; `echo`, `var_dump` and property reads observe the runtime value.
- EIR updates each member's local type and its owner-slot payload type, but leaves the ref-cell local slot's frame representation alone (`Builder::set_local_payload_php_type`): the slot must keep holding the cell pointer.
- Groups are created only for the plain variable `$r = &$c` shape, not for reference returns, foreach value aliases or captures, so their owner/retain/release sequences are unchanged.

## Tried and ruled out
- Reading every reference-bound `Void` local as `Mixed`: `LoadRefCellValue` returned zero for a raw cell, and the widening affected every ref-bound local.
- Widening the ref-cell local slot's storage type to the payload: it destroyed the cell-pointer layout and segfaulted an object alias.

## Watch out
- `invalidSnapshot` in `tests/codegen/types/nullable_fallback_flow.rs` depended on the stale type to defer a closure TypeError to runtime; the fixed checker rejects it at compile time, so the case moved to `tests/error_tests/type_system.rs`.
- Retyping a reference alias from `int` to `string` still hits the ordinary local retype refusal; that is a separate, pre-existing limitation.
