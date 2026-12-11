---
title: "mhash_get_hash_name() - internals"
description: "Compiler internals for mhash_get_hash_name(): lowering path, type checks, and runtime helpers."
---

## `mhash_get_hash_name()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_surfaces.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_surfaces.rs)
- **Lowering**: [`src/hash_prelude/build/functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/hash_prelude/build/functions.rs) (`mhash_get_hash_name`)
- **Function symbol**: `mhash_get_hash_name()`


### Lowering notes

- Implemented by the compiler-injected hash prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function mhash_get_hash_name(int $algo): string|false
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/string/mhash_get_hash_name.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/string/mhash_get_hash_name.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `mhash_get_hash_name()`](../../../php/builtins/string/mhash_get_hash_name.md)
