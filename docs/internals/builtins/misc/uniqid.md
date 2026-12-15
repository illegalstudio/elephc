---
title: "uniqid() - internals"
description: "Compiler internals for uniqid(): lowering path, type checks, and runtime helpers."
---

## `uniqid()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data/standard_system.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data/standard_system.rs)
- **Lowering**: [`src/version_prelude.rs`](https://github.com/illegalstudio/elephc/blob/main/src/version_prelude.rs) (`uniqid`)
- **Function symbol**: `uniqid()`


### Lowering notes

- Implemented by the compiler-injected version prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function uniqid(string $prefix = '', bool $more_entropy = false): string
```

## What the type checker enforces

- **Arity**: takes 0–2 arguments (2 optional).

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `uniqid()`](../../../php/builtins/misc/uniqid.md)
