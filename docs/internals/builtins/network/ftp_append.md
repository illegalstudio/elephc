---
title: "ftp_append() - internals"
description: "Compiler internals for ftp_append(): lowering path, type checks, and runtime helpers."
---

## `ftp_append()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_ftp.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_ftp.rs)
- **Lowering**: [`src/ftp_prelude/build/transfer_functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/ftp_prelude/build/transfer_functions.rs) (`ftp_append`)
- **Function symbol**: `ftp_append()`


### Lowering notes

- Implemented by the compiler-injected ftp prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function ftp_append(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY): bool
```

## What the type checker enforces

- **Arity**: takes 3–4 arguments (1 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/ftp/ftp_append.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/ftp/ftp_append.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `ftp_append()`](../../../php/builtins/network/ftp_append.md)
