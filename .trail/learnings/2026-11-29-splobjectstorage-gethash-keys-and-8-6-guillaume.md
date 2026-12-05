---
title: SplObjectStorage getHash keys and 8.6 mutation guard
author: Guillaume
date: 2026-11-29
branch: feat/php-8.6-support
touches:
  - src/types/checker/builtin_spl_classes/object_storage.rs
  - src/types/checker/builtin_spl_classes/common.rs
  - src/ir_lower/program/spl_support.rs
  - tests/codegen/spl/object_storage_php86.rs
  - docs/php/spl.md
  - docs/php/php-8.6.md
---

## Decided
- Key SplObjectStorage by the value returned from getHash() instead of by object identity: attach/detach/contains/offsetGet all scan a parallel `hashes` array, so an overridden getHash makes two distinct objects with the same string share an entry while the first attached object stays stored. The default getHash returns php-src's 32-character identity hash built from spl_object_id().
- Model the 8.6 guard with a protected static `$__elephcHashDepth` counter incremented around the internal `$this->getHash()` dispatch, and throw `Error: Modification of SplObjectStorage during getHash() is prohibited` from attach, detach, setInfo and every path that reaches them (offsetSet/offsetUnset/addAll/removeAll/removeAllExcept). A direct `$storage->getHash()` call does not increment the depth, so it may still mutate, matching php-src.
- Gate the guard on `compile_php_version() >= Php86`; PHP 8.5 still allows the mutation.

## Tried and ruled out
- Calling spl_object_hash() from the synthetic default getHash: the builtin carries PHP 8.6's deprecation, so a compiled 8.6 program would emit a spurious compile-time deprecation. `str_pad(dechex(spl_object_id($obj)), 16, "0", STR_PAD_LEFT) . "0000000000000000"` reproduces the same 32-character shape without touching the deprecated surface.
- Declaring the public methods with `object $object`: offsetExists/offsetGet/offsetSet/offsetUnset must keep the ArrayAccess `mixed` ABI or EIR rejects the implementation ("Cannot change optional parameter layout" / "unsupported physical signature difference"). attach/detach/contains/getHash can take `object`, and offsetSet's `$info` cannot gain a default because of the interface layout check.
- Adding the guard only to attach/detach: setInfo mutates the current entry and php-src guards it too; `removeAllExcept` also rebuilt objects/infos without hashes, which desynchronized the parallel arrays and silently kept the wrong entry.

## Watch out
- Builtin SPL method bodies are lowered on demand by `src/ir_lower/program/spl_discovery.rs`; every new internal helper must be added to `is_supported_builtin_spl_method` or the dynamic dispatch slot stays null and the program jumps to address 0. The `__elephcIndexOf`-style fixed-point loop only discovers helpers named by already-lowered bodies.
- Any body that rebuilds the storage arrays must rebuild `hashes` in the same loop; the SPL regression suite catches the mismatch only through bulk operations.
