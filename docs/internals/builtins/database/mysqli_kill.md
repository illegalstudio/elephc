---
title: "mysqli_kill() - internals"
description: "Compiler internals for mysqli_kill(): lowering path, type checks, and runtime helpers."
---

## `mysqli_kill()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data/mysqli.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data/mysqli.rs)
- **Lowering**: [`src/mysqli_prelude/build/procedural.rs`](https://github.com/illegalstudio/elephc/blob/main/src/mysqli_prelude/build/procedural.rs) (`mysqli_kill`)
- **Function symbol**: `mysqli_kill()`


### Lowering notes

- Implemented by the compiler-injected mysqli prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function mysqli_kill(mixed $mysql, int $process_id): bool
```

## What the type checker enforces

- **Arity**: takes exactly 2 arguments.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `mysqli_kill()`](../../../php/builtins/database/mysqli_kill.md)
