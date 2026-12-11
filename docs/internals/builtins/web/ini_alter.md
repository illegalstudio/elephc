---
title: "ini_alter() - internals"
description: "Compiler internals for ini_alter(): lowering path, type checks, and runtime helpers."
---

## `ini_alter()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data/standard_web.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data/standard_web.rs)
- **Lowering**: [`src/shared_ini_prelude.rs`](https://github.com/illegalstudio/elephc/blob/main/src/shared_ini_prelude.rs) (`ini_alter`)
- **Function symbol**: `ini_alter()`


### Lowering notes

- Implemented by the compiler-injected web prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function ini_alter(string $option, string|int|float|bool|null $value): string|false
```

## What the type checker enforces

- **Arity**: takes exactly 2 arguments.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `ini_alter()`](../../../php/builtins/web/ini_alter.md)
