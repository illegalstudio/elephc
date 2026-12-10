---
title: "ftp_nlist() - internals"
description: "Compiler internals for ftp_nlist(): lowering path, type checks, and runtime helpers."
---

## `ftp_nlist()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_ftp.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_ftp.rs)
- **Lowering**: [`src/ftp_prelude/build/functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/ftp_prelude/build/functions.rs) (`ftp_nlist`)
- **Function symbol**: `ftp_nlist()`


### Lowering notes

- Implemented by the compiler-injected ftp prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function ftp_nlist(mixed $ftp, string $directory): array|false
```

## What the type checker enforces

- **Arity**: takes exactly 2 arguments.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/ftp/ftp_nlist.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/ftp/ftp_nlist.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `ftp_nlist()`](../../../php/builtins/network/ftp_nlist.md)
