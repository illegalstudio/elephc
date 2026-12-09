---
title: Exactly-null narrowing boundaries after review
author: Guillaume
date: 2026-12-09
branch: fix/null-local-narrowing
id: l-b491c2be
scope: repo
status: active
src: agent
touches:
  - src/types/checker/loop_storage.rs
  - src/types/checker/stmt_check/control_flow.rs
  - tests/codegen/types/narrowing.rs
  - tests/error_tests/type_system.rs
---

## Decided
- The exactly-null join (`$x = null; if ($x === null) { $x = <object|int>; }`) only accepts the strict `$x === null` spelling, in either operand order. `!== null`, `isset`, `!is_null` and a leading `!` select the other arm and must not drop it.
- Integers require a stable binding for the join; statics are excluded (a re-entrant call can reset them). Objects accept a stable binding or `static_local_keeps_class`.
- The join flag is `else_adds_no_type`, not `else_unreachable`: a static's else arm runs on later calls but contributes the same class.
- The `static $x = init;` declaration is not a per-call write: `collect_value_assignments` records it in `shared_bindings` and only walks the initializer, so `static $c = null` does not poison `single_class_written_locals`.
- The `static` opposite-guard, `elseif`-chain and two-class tests are pinned in `tests/error_tests/type_system.rs`; the reversed `null === $c` spelling is pinned in `tests/codegen/types/narrowing.rs`.

## Tried and ruled out
- Letting `is_null($c)` / `!isset($c)` use the join: the EIR backend fails with `prop_get for receiver PHP type Void`; the checker now refuses those spellings with a normal diagnostic. Tracked in #2697.
- A boolean-chain guard (`$c === null && $flag`) hits a pre-existing checker/EIR disagreement (EIR `prop_get` on `Void`); tracked in #2696.
- `eval('$c = null;')` after the join is not caused by the join: eval widens the local to mixed on main too.

## Watch out
- `$r = &$c` on a static is legal PHP 8.5; the existing reset test is valid.
- `||` with the null test as an operand is sound and compiles: the null test is true, so the then arm always runs.
