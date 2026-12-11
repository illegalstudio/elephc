---
title: "socket_set_timeout() - internals"
description: "Compiler internals for socket_set_timeout(): lowering path, type checks, and runtime helpers."
---

## `socket_set_timeout()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data/standard_io.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data/standard_io.rs)
- **Lowering**: [`src/version_prelude.rs`](https://github.com/illegalstudio/elephc/blob/main/src/version_prelude.rs) (`socket_set_timeout`)
- **Function symbol**: `socket_set_timeout()`


### Lowering notes

- Implemented by the compiler-injected version prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function socket_set_timeout(mixed $stream, int $seconds, int $microseconds = 0): bool
```

## What the type checker enforces

- **Arity**: takes 2–3 arguments (1 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/filesystem/socket_set_timeout.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/filesystem/socket_set_timeout.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `socket_set_timeout()`](../../../php/builtins/io/socket_set_timeout.md)
