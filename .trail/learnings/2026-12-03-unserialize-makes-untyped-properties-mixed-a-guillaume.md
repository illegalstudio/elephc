---
title: "unserialize makes untyped properties Mixed: a type fact must hold for every writer"
author: Guillaume
date: 2026-12-03
branch: fix/unserialize-untyped-slot
cost: { minutes: 600, tokens: 9536288 }
touches:
  - src/types/checker/schema/property_default_selectors.rs
  - src/types/checker/stmt_check/assignments/properties.rs
  - src/types/checker/type_compat/object_types.rs
---

## Decided
`unserialize()` is a writer of unknown type for every untyped instance property of every class it can build: the payload names the class and the values. A program that can hydrate objects therefore types those slots `Mixed` (boxed, the layout of `public mixed $d`) at schema time: `widen_untyped_properties_for_hydration` in types/checker/schema/property_default_selectors.rs, run from `normalize` once schemas are complete. It covers non-declared, non-reference instance properties of non-internal classes, null-only slots included (a boxed null); declared types keep php's TypeError, static properties are not written by hydration. `Checker::program_can_hydrate_objects` then keeps the two later retypers away from those slots: `refine_object_property_type` (write refinement) and `propagate_constructor_arg_type` (promoted constructor arguments). The fact comes from the existing pre-check define walk (`collect_defines_*`), which now also records: a call to `unserialize`, the name as a string literal / literal concatenation / first-class callable (`array_map('unserialize', ..)`, `call_user_func`, `$f = 'unserialize'`), `eval()`, the internal web-prelude session decoder `__elephc_session_decode`, and the internal classes `PDOStatement` / `mysqli_result` (fetchObject, FETCH_CLASS, fetch_object write column values by property name). The IR-level fact of d83181164b (`module_uses_unserialize`, a RuntimeCall scan) is too late for the checker; this is its AST twin.
Cost measured: a 10M-iteration loop over two untyped int properties, 8.886G instructions without and 9.612G with one `unserialize()` call in the program (+8%); asm of a 560k-line program grows 0.1%.

## Tried and ruled out
A runtime guard alone in `__rt_obj_store_prop` (refuse a value the compiled slot cannot hold): php stores the value, so the guard would turn valid programs into TypeErrors; kept only as a safety net for slots the fact misses. Widening after the checker (at lowering): expression types were already fixed from the narrow slot. Narrowing the widening by a literal `allowed_classes` option: not done, left for the owner.

## Watch out
The walk is syntactic: a function name built at run time is not seen (and a dynamic call to a builtin is not compiled anyway: "Call to undefined function <dynamic>()"). Untyped properties of classes the compiler declares itself keep their layout. Separate, older defects met while probing and NOT fixed: `R:` back-references inside an object body make unserialize return false even for declared `mixed` slots; `array_map('unserialize', [..])` returns 0; an array literal of property reads from a Mixed-typed receiver (`[$o->s, $o->a]` after `$o = unserialize(..)`) prints 0 for strings and arrays; `public $d = 5` plus a write of a string elsewhere fails to compile (propinit assigns Int to a Str slot).
