---
title: "readline_completion_function() - internals"
description: "Compiler internals for readline_completion_function(): lowering path, type checks, and runtime helpers."
---

## `readline_completion_function()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_readline.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_readline.rs)
- **Lowering**: [`src/readline_prelude/build/functions.rs`](https://github.com/illegalstudio/elephc/blob/main/src/readline_prelude/build/functions.rs) (`readline_completion_function`)
- **Function symbol**: `readline_completion_function()`


### Lowering notes

- Implemented by the compiler-injected readline prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function readline_completion_function(mixed $callback): bool
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/readline/readline_completion_function.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/readline/readline_completion_function.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `readline_completion_function()`](../../../php/builtins/io/readline_completion_function.md)
