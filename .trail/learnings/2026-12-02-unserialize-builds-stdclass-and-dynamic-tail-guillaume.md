---
title: unserialize builds stdClass and dynamic-tail objects without their property hash
author: Guillaume
date: 2026-12-02
branch: fix/unserialize-stdclass-properties
cost: { minutes: 240, tokens: 8568275 }
touches:
  - docs/internals/the-runtime.md
  - docs/php/types.md
  - src/codegen_support/runtime/objects/new_by_name.rs
  - src/codegen_support/runtime/system/unserialize/storage_aarch64.rs
  - src/codegen_support/runtime/system/unserialize/storage_x86_64.rs
  - tests/codegen/serialize.rs
  - tests/codegen/serialize/stdclass_dynamic_properties.rs
---

## Decided
__rt_new_by_name allocated every class from the _classes_by_name size and zeroed it, so an stdClass built by unserialize had a null hash at +8 while new stdClass (__rt_stdclass_new) always owns one. json_encode of stdClass reads that hash without a null check and faulted. The fix is at the allocator: a class whose _class_object_dynamic_prop_flags entry is set gets __rt_hash_new(4, 7) stored at payload_size-8 right after zeroing and before the property-default thunk, which is what emit_object_allocation does for new C. __rt_obj_store_prop then keeps a name that matches no declared row: it stores it through __rt_unser_store_entry into that tail hash (creating the hash if it is null), and an integer wire key (i:5;) is spelled as its decimal text because stdClass property reads look keys up by string. No guard was added to json_encode: every program-built stdClass (new, cast, json_decode, clone, reflection newInstance) already owns the hash, so the unserialized object was the malformed one. Eval needs no change of its own: its unserialize() runs the shared runtime parser. FORMAT_VERSION stays: no eval IR or segments changed.

## Tried and ruled out
Special-casing stdClass in __rt_new_by_name by calling __rt_stdclass_new would have left classes with #[AllowDynamicProperties] with a null tail and still dropping undeclared names; the flag table covers both. Storing an integer key as an integer hash key looked right in json_encode and var_dump but read back null through $o->{'1'}.

## Watch out
A class with no dynamic tail (no attribute, no program write that reaches it) still drops an undeclared name where php creates it with a deprecation; giving it storage is a design decision (program-usage gating versus a tail on every class when unserialize is reachable). serialize() of an stdClass omits its dynamic properties, foreach over a Mixed stdClass yields nothing and var_dump shows [5] instead of ["5"] for a numeric name: all three reproduce on program-built objects and are not part of this fix. var_dump of an untyped property holding null crashes (class A { public $d = null; } var_dump(new A);) and json_encode prints the null sentinel for it, on f63e60e6c9 with no unserialize involved. Probe programs that need md5 or Reflection cannot link bridges from a copied compiler; point every ELEPHC_*_LIB_DIR at the target debug directory. unserialize returns false from 512 nested levels where php accepts 4096 by default.
