---
title: "ftp_delete() - internals"
description: "Compiler internals for ftp_delete(): lowering path, type checks, and runtime helpers."
---

## `ftp_delete()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_ftp.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_ftp.rs)
- **Lowering**: [`src/ftp_prelude/build/functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/ftp_prelude/build/functions.rs) (`ftp_delete`)
- **Function symbol**: `ftp_delete()`


### Lowering notes

- Implemented by the compiler-injected ftp prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function ftp_delete(mixed $ftp, string $filename): bool
```

## What the type checker enforces

- **Arity**: takes exactly 2 arguments.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/ftp/ftp_delete.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/ftp/ftp_delete.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `ftp_delete()`](../../../php/builtins/network/ftp_delete.md)
