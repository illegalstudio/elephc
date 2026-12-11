---
title: "shm_attach() - internals"
description: "Compiler internals for shm_attach(): lowering path, type checks, and runtime helpers."
---

## `shm_attach()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_sysv.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_sysv.rs)
- **Lowering**: [`src/sysv_prelude/surface.php`](https://github.com/illegalstudio/elephc/blob/main/src/sysv_prelude/surface.php) (`shm_attach`)
- **Function symbol**: `shm_attach()`


### Lowering notes

- Implemented by the compiler-injected System V IPC prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function shm_attach(int $key, ?int $size = null, int $permissions = 438): SysvSharedMemory|false
```

## What the type checker enforces

- **Arity**: takes 1–3 arguments (2 optional).

## Eval interpreter (magician)

Eval resolves the same native prelude declaration the AOT program calls ([`src/sysv_prelude/surface.php`](https://github.com/illegalstudio/elephc/blob/main/src/sysv_prelude/surface.php)); there is no separate `eval_builtin!` binding, so named and dynamic calls share the compiled by-reference call machinery.

## Cross-references

- [User reference for `shm_attach()`](../../../php/builtins/io/shm_attach.md)
