---
title: "hash_hkdf() - internals"
description: "Compiler internals for hash_hkdf(): lowering path, type checks, and runtime helpers."
---

## `hash_hkdf()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_surfaces.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_surfaces.rs)
- **Lowering**: [`src/hash_prelude/build/functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/hash_prelude/build/functions.rs) (`hash_hkdf`)
- **Function symbol**: `hash_hkdf()`


### Lowering notes

- Implemented by the compiler-injected hash prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function hash_hkdf(string $algo, string $key, int $length = 0, string $info = '', string $salt = ''): string
```

## What the type checker enforces

- **Arity**: takes 2–5 arguments (3 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/string/hash_hkdf.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/string/hash_hkdf.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `hash_hkdf()`](../../../php/builtins/string/hash_hkdf.md)
