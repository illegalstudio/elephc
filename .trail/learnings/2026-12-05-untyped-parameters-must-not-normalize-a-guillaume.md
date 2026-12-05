---
title: Untyped parameters must not normalize a boxed array payload
author: Guillaume
date: 2026-12-05
branch: feat/php-8.6-support
touches:
  - src/ir_lower/expr/call_arg_coercion.rs
  - tests/codegen/arrays/nested.rs
---

## Decided
- `unbox_array_param_storage()` only asks for indexed normalization when the callee declares `array<T>` or `?array<T>`. An untyped parameter is PHP `mixed`, and a bare `array` is `TypeExpr::Named("array")` keeping the caller hash keys, so both take the plain `MixedUnbox` payload.
- The previous predicate `!matches!(..., Some(TypeExpr::Named(_)))` also normalized untyped (`None`) parameters. The checker infers those as `array<...>` from the call site, so the unbox result was typed with raw element slots while `Immediate::Bool(true)` rebuilt it as boxed `Mixed` cells. The callee then read boxed cells as nested hash pointers: difffuzz seed 9 case 38/123 turned from baseline mismatches into SIGSEGV.
- Regression tests in `tests/codegen/arrays/nested.rs` pass a nested hash to an untyped parameter, directly and through `array_merge`; both crashed before the fix.

## Tried and ruled out
- Treating this as the pre-existing recursive array-merge bug: main also prints the wrong `[[],[]]` flatten for `$o = array_merge($o, flat($v))`, but it does not crash. The difffuzz baseline already records that mismatch; only the crash was new.
- Disabling normalization for every non-declared parameter: declared `array<mixed>`/`array<int>` parameters read packed slots, so `array<T>` still opts in.

## Watch out
- Unwrap `TypeExpr::Nullable(inner)` before checking `TypeExpr::Array`; `array<T>|null` parses as a Union and its storage is `Mixed`, so it never reaches this arm.
- `sig.param_type_exprs` is the declaration, not the inferred signature. Do not decide normalization from `sig.params[index].1`, or call-site inference changes the answer again.
