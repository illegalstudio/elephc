---
title: "imagegammacorrect() - internals"
description: "Compiler internals for imagegammacorrect(): lowering path, type checks, and runtime helpers."
---

## `imagegammacorrect()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data/gd.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data/gd.rs)
- **Lowering**: [`src/image_prelude.rs`](https://github.com/illegalstudio/elephc/blob/main/src/image_prelude.rs) (`imagegammacorrect`)
- **Function symbol**: `imagegammacorrect()`


### Lowering notes

- Implemented by the compiler-injected image prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function imagegammacorrect(mixed $image, float $input_gamma, float $output_gamma): bool
```

## What the type checker enforces

- **Arity**: takes exactly 3 arguments.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `imagegammacorrect()`](../../../php/builtins/image/imagegammacorrect.md)
