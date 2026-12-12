---
title: Null-only untyped property descriptors carry tag 8
author: Guillaume
date: 2026-12-03
branch: fix/untyped-null-property-slot
cost: { minutes: 1752, tokens: 9073953 }
touches:
  - src/codegen_support/runtime/data/user.rs
  - src/codegen_support/sentinels.rs
  - src/codegen_support/runtime/system/unserialize/storage_aarch64.rs
  - src/codegen_support/runtime/system/unserialize/storage_x86_64.rs
---

## Decided
An untyped property that no write in the program gives a non-null value stays `Void` in the checker (infer_untyped_property_default_type, schema/classes/properties.rs) and its propinit stores the in-band null sentinel in the low word. The per-class descriptors disagreed about that slot: `_class_json_desc_*` gave Void tag 0 (json_encode printed 9223372036854775806) and the var_dump/print_r/serialize rows (`serialized_property_payload_tag`, `_ => 7`) gave it the boxed-Mixed tag (var_dump dereferenced the sentinel: SIGSEGV after `["d"]=>`). The slot is right (null-only, owns nothing, GC descriptor 0), the descriptors were wrong. Every descriptor row now carries NULL_ONLY_PROPERTY_TAG (8) for a non-reference Void/Never slot (`property_slot_is_null_only` / `property_row_payload_tag` in runtime/data/user.rs). Every walker already renders tag 8 as NULL without reading the word. `__rt_obj_store_prop` (both targets) ignores a hydrated value aimed at a tag-8 row, like an unknown key, because the slot has no storage for it. No layout change, no perf change, no FORMAT_VERSION bump (codegen runtime data only, not segments.rs or the eval IR).

## Tried and ruled out
Making var_dump tolerate the sentinel in its Mixed path: it hides a mis-typed slot and leaves json_encode wrong. Boxing every Void-only slot (propinit stores a boxed null, checker widens Void to Mixed at the end): it would make unserialize / Reflection setValue sound for these slots, but costs one boxed cell per object per null-only property and changes layout, so it was left as an option for the owner to decide. Widening at the checker when the program calls unserialize: same cost class, not done.

## Watch out
unserialize into an untyped property whose inferred type is concrete is unsound in general (`public $d = 5` + a serialized string stores the string pointer as an int); for a null-only slot the value is now dropped (all readers agree on NULL, php says the string). Separate defects found while probing and NOT fixed: `public $d = 5;` with only `$o->d = null` elsewhere is rebound to Void and loses the default 5 (refined_untyped_property_assignment_type, `PhpType::Int if current != val_ty`); `clone $o` fails to compile ("prop_set assigning Mixed to C::$d with Void in clone_apply") for a null-only property when the program also reads `$argv`; var_export of an object with a float property leaks three strings under --heap-debug; eval()-declared classes do not have this defect but eval serialize(new A) prints stdClass and var_export of an object is refused.
