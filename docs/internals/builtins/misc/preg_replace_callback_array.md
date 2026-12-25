---
title: "preg_replace_callback_array() — internals"
description: "Compiler internals for preg_replace_callback_array(): lowering path, type checks, and runtime helpers."
sidebar:
  order: 304
---

## `preg_replace_callback_array()` — internals

## Where it lives

- **Signature**: [`src/builtins/callables/preg_replace_callback_array.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/callables/preg_replace_callback_array.rs)
- **Lowering**: [`src/builtins/semantics.rs`:433](https://github.com/illegalstudio/elephc/blob/main/src/builtins/semantics.rs#L433) (`lower_registry_call`)
- **Function symbol**: `lower_registry_call()`


### Lowering notes

- Uses the `runtime_call` strategy from the single-source builtin descriptor.
- Emits the typed EIR target `runtime.preg_replace_callback_array` through `BuiltinLoweringContext`.
- The backend resolves that typed target through `src/codegen/lower_inst/runtime_calls.rs`; PHP builtin names do not participate in dispatch.

## Semantic descriptor

- **Target strategy**: `runtime_call`
- **Validation**: `checker_hook`
- **Result type source**: `checked`
- **Result ownership**: `may_alias_arguments`
- **Effects**: `static (16 declared effects)`
- **Requirements**: `static (0 requirements)`
- **Callable policy**: `static_only`
- **Target support**: `macos-aarch64`, `linux-aarch64`, `linux-x86_64`

## EIR and runtime boundary

- **Typed EIR target**: `runtime.preg_replace_callback_array`
- **Backend boundary**: `src/codegen/lower_inst/runtime_calls.rs` resolves the typed target without PHP-name dispatch.

## Signature summary

```php
function preg_replace_callback_array(mixed $pattern, mixed $subject, int $limit = -1, mixed $count = null, int $flags = 0): mixed
```

## What the type checker enforces

- **Arity**: takes 2–5 arguments (3 optional).
- **By-reference parameters**: `$count`.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/regex/preg_replace_callback_array.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/regex/preg_replace_callback_array.rs) (`eval_builtin!`)
- **Dispatch hooks**: `direct`, `values`
- **By-reference parameters**: `$count`.

## Cross-references

- [User reference for `preg_replace_callback_array()`](../../../php/builtins/misc/preg_replace_callback_array.md)
