---
title: "readline_callback_handler_install() - internals"
description: "Compiler internals for readline_callback_handler_install(): lowering path, type checks, and runtime helpers."
---

## `readline_callback_handler_install()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_readline.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_readline.rs)
- **Lowering**: [`src/readline_prelude/build/functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/readline_prelude/build/functions.rs) (`readline_callback_handler_install`)
- **Function symbol**: `readline_callback_handler_install()`


### Lowering notes

- Implemented by the compiler-injected readline prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function readline_callback_handler_install(string $prompt, mixed $callback): bool
```

## What the type checker enforces

- **Arity**: takes exactly 2 arguments.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/readline/readline_callback_handler_install.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/readline/readline_callback_handler_install.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `readline_callback_handler_install()`](../../../php/builtins/io/readline_callback_handler_install.md)
