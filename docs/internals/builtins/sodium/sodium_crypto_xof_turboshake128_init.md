---
title: "sodium_crypto_xof_turboshake128_init() - internals"
description: "Compiler internals for sodium_crypto_xof_turboshake128_init(): lowering path, type checks, and runtime helpers."
---

## `sodium_crypto_xof_turboshake128_init()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_sodium.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_sodium.rs)
- **Lowering**: [`src/sodium_prelude/php86.rs`](https://github.com/illegalstudio/elephc/blob/main/src/sodium_prelude/php86.rs) (`sodium_crypto_xof_turboshake128_init`)
- **Function symbol**: `sodium_crypto_xof_turboshake128_init()`


### Lowering notes

- Implemented by the compiler-injected sodium prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function sodium_crypto_xof_turboshake128_init(?int $domain = null): SodiumCryptoXofTurboshake128State
```

## What the type checker enforces

- **Arity**: takes 0–1 arguments (1 optional).

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `sodium_crypto_xof_turboshake128_init()`](../../../php/builtins/sodium/sodium_crypto_xof_turboshake128_init.md)
