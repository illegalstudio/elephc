---
title: "ftp_chmod() - internals"
description: "Compiler internals for ftp_chmod(): lowering path, type checks, and runtime helpers."
---

## `ftp_chmod()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_ftp.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_ftp.rs)
- **Lowering**: [`src/ftp_prelude/build/functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/ftp_prelude/build/functions.rs) (`ftp_chmod`)
- **Function symbol**: `ftp_chmod()`


### Lowering notes

- Implemented by the compiler-injected ftp prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function ftp_chmod(mixed $ftp, int $permissions, string $filename): int|false
```

## What the type checker enforces

- **Arity**: takes exactly 3 arguments.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/ftp/ftp_chmod.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/ftp/ftp_chmod.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `ftp_chmod()`](../../../php/builtins/network/ftp_chmod.md)
