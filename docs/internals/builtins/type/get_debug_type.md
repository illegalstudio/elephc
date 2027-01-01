---
title: "get_debug_type() - internals"
description: "Compiler internals for get_debug_type(): lowering path, type checks, and runtime helpers."
---

## `get_debug_type()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data/standard_types.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data/standard_types.rs)
- **Lowering**: [`src/version_prelude.rs`](https://github.com/illegalstudio/elephc/blob/main/src/version_prelude.rs) (`get_debug_type`)
- **Function symbol**: `get_debug_type()`


### Lowering notes

- Implemented by the compiler-injected version prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function get_debug_type(mixed $value): string
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `get_debug_type()`](../../../php/builtins/type/get_debug_type.md)
