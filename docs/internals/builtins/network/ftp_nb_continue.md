---
title: "ftp_nb_continue() - internals"
description: "Compiler internals for ftp_nb_continue(): lowering path, type checks, and runtime helpers."
---

## `ftp_nb_continue()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_ftp.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_ftp.rs)
- **Lowering**: [`src/ftp_prelude/build/transfer_functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/ftp_prelude/build/transfer_functions.rs) (`ftp_nb_continue`)
- **Function symbol**: `ftp_nb_continue()`


### Lowering notes

- Implemented by the compiler-injected ftp prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function ftp_nb_continue(mixed $ftp): int
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/ftp/ftp_nb_continue.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/ftp/ftp_nb_continue.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `ftp_nb_continue()`](../../../php/builtins/network/ftp_nb_continue.md)
