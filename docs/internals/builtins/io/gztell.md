---
title: "gztell() - internals"
description: "Compiler internals for gztell(): lowering path, type checks, and runtime helpers."
---

## `gztell()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data.rs)
- **Lowering**: [`src/gz_prelude.rs`](https://github.com/illegalstudio/elephc/blob/main/src/gz_prelude.rs) (`gztell`)
- **Function symbol**: `gztell()`


### Lowering notes

- Implemented by the compiler-injected zlib prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function gztell(mixed $stream): mixed
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `gztell()`](../../../php/builtins/io/gztell.md)
