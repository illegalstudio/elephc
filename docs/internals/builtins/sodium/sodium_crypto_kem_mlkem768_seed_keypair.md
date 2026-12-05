---
title: "sodium_crypto_kem_mlkem768_seed_keypair() - internals"
description: "Compiler internals for sodium_crypto_kem_mlkem768_seed_keypair(): lowering path, type checks, and runtime helpers."
---

## `sodium_crypto_kem_mlkem768_seed_keypair()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_sodium.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_sodium.rs)
- **Lowering**: [`src/sodium_prelude/php86.rs`](https://github.com/illegalstudio/elephc/blob/main/src/sodium_prelude/php86.rs) (`sodium_crypto_kem_mlkem768_seed_keypair`)
- **Function symbol**: `sodium_crypto_kem_mlkem768_seed_keypair()`


### Lowering notes

- Implemented by the compiler-injected sodium prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function sodium_crypto_kem_mlkem768_seed_keypair(string $seed): string
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `sodium_crypto_kem_mlkem768_seed_keypair()`](../../../php/builtins/sodium/sodium_crypto_kem_mlkem768_seed_keypair.md)
