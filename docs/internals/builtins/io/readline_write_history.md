---
title: "readline_write_history() - internals"
description: "Compiler internals for readline_write_history(): lowering path, type checks, and runtime helpers."
---

## `readline_write_history()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_readline.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_readline.rs)
- **Lowering**: [`src/readline_prelude/build/functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/readline_prelude/build/functions.rs) (`readline_write_history`)
- **Function symbol**: `readline_write_history()`


### Lowering notes

- Implemented by the compiler-injected readline prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function readline_write_history(?string $filename = null): bool
```

## What the type checker enforces

- **Arity**: takes 0–1 arguments (1 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/readline/readline_write_history.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/readline/readline_write_history.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `readline_write_history()`](../../../php/builtins/io/readline_write_history.md)
