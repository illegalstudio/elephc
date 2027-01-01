---
title: "imagecopyresized() - internals"
description: "Compiler internals for imagecopyresized(): lowering path, type checks, and runtime helpers."
---

## `imagecopyresized()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data/gd.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data/gd.rs)
- **Lowering**: [`src/image_prelude.rs`](https://github.com/illegalstudio/elephc/blob/main/src/image_prelude.rs) (`imagecopyresized`)
- **Function symbol**: `imagecopyresized()`


### Lowering notes

- Implemented by the compiler-injected image prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function imagecopyresized(mixed $dst_image, mixed $src_image, int $dst_x, int $dst_y, int $src_x, int $src_y, int $dst_width, int $dst_height, int $src_width, int $src_height): bool
```

## What the type checker enforces

- **Arity**: takes exactly 10 arguments.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `imagecopyresized()`](../../../php/builtins/image/imagecopyresized.md)
