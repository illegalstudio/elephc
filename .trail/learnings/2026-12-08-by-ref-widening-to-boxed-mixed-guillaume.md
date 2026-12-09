---
title: "By-ref widening to boxed Mixed and Magician staging: where the flags must travel"
author: Guillaume
date: 2026-12-08
branch: m3-eval
touches:
  - crates/elephc-magician/src/context/callable_descriptor.rs
---

## Decided
- m3 widens a by-ref scalar parameter (`int &$x`) to a boxed Mixed cell when the function is reachable by name, stores another type, or is widened by an alias. The callee converts in place at entry. Every consumer that stages a marker must know the PHYSICAL layout: a registered function carries flags bit0 by_ref, bit1 tagged_scalar, bit2 boxed_ref; a descriptor-decoded function (`aot(...)` closures, `crates/elephc-magician/src/context/callable_descriptor.rs`) now derives them from the signature type table (tag 7 with 8 byte stack size is boxed Mixed, tag 7 with 16 is the tagged scalar). The declared type spec still wins for PHP-visible checks.
- Boxed by-ref params skip the pre-binding coercion when a ref target exists (`function_binding.rs`), because coercing hands staging a detached copy that cannot publish back; the callee guard converts in place.
- The Magician staging has ONE guard (`function_staging.rs`: param_type dropped when boxed and not tagged); two overlapping guards came out of the m3-int merge and were collapsed.
- Backtrace frame capture must branch on `local_load_mixed_ownership` (Borrowed / Owned / OwnedWhenRefCell) AND clone for by-ref slots; the merge had kept only the clone and leaked one boxed bool per trace.
## Tried and ruled out
- Forcing ManagedMixed pins for every Mixed slot: result right, write-back dropped (`11:integer:4`).
- Adding a second by-ref guard in staging: does nothing once the first exists.
## Watch out
- A nameless NativeFunction in a Magician debug line means a descriptor-decoded function, not a registered one; its flags never came from registration.
- A compiler panic "backtrace hidden argument collector PHP type Iterable" appears for by-ref functions called through call_user_func_array with a keyed tail; fixed by reading the collector as Mixed.
- The method-descriptor decode path (native_methods) was not audited for the same missing storage flags.
