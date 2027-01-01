---
title: "imagecreatefromwebp() - internals"
description: "Compiler internals for imagecreatefromwebp(): lowering path, type checks, and runtime helpers."
---

## `imagecreatefromwebp()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data/gd.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data/gd.rs)
- **Lowering**: [`src/image_prelude.rs`](https://github.com/illegalstudio/elephc/blob/main/src/image_prelude.rs) (`imagecreatefromwebp`)
- **Function symbol**: `imagecreatefromwebp()`


### Lowering notes

- Implemented by the compiler-injected image prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function imagecreatefromwebp(string $filename): mixed
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `imagecreatefromwebp()`](../../../php/builtins/image/imagecreatefromwebp.md)
