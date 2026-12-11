---
title: "msg_remove_queue() - internals"
description: "Compiler internals for msg_remove_queue(): lowering path, type checks, and runtime helpers."
---

## `msg_remove_queue()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_sysv.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_sysv.rs)
- **Lowering**: [`src/sysv_prelude/surface.php`](https://github.com/illegalstudio/elephc/blob/main/src/sysv_prelude/surface.php) (`msg_remove_queue`)
- **Function symbol**: `msg_remove_queue()`


### Lowering notes

- Implemented by the compiler-injected System V IPC prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function msg_remove_queue(SysvMessageQueue $queue): bool
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

Eval resolves the same native prelude declaration the AOT program calls ([`src/sysv_prelude/surface.php`](https://github.com/illegalstudio/elephc/blob/main/src/sysv_prelude/surface.php)); there is no separate `eval_builtin!` binding, so named and dynamic calls share the compiled by-reference call machinery.

## Cross-references

- [User reference for `msg_remove_queue()`](../../../php/builtins/io/msg_remove_queue.md)
