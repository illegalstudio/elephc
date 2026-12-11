---
title: "register_tick_function() - internals"
description: "Compiler internals for register_tick_function(): lowering path, type checks, and runtime helpers."
---

## `register_tick_function()` - internals

## Where it lives

- **Signature**: [`src/builtins/system/register_tick_function.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/system/register_tick_function.rs)
- **Lowering**: [`src/builtins/semantics.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/semantics.rs) (`lower_registry_call`)
- **Function symbol**: `lower_registry_call()`


### Lowering notes

- Uses the `eir_primitive` strategy from the single-source builtin descriptor.
- Emits backend-neutral EIR primitives or a small EIR graph through `BuiltinLoweringContext`.

## Semantic descriptor

- **Target strategy**: `eir_primitive`
- **Validation**: `signature`
- **Result type source**: `declared`
- **Result ownership**: `non_heap`
- **Effects**: `static (8 declared effects)`
- **Requirements**: `static (0 requirements)`
- **Callable policy**: `direct_only`
- **Target support**: `macos-aarch64`, `ios-arm64`, `ios-sim-arm64`, `linux-aarch64`, `linux-x86_64`

## EIR and runtime boundary

- **Typed EIR target**: descriptor-emitted EIR primitives or graph; no opaque builtin call remains.

## Signature summary

```php
function register_tick_function(mixed $callback, ...$args): bool
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.
- **Variadic**: collects excess arguments into `$args`.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- [User reference for `register_tick_function()`](../../../php/builtins/misc/register_tick_function.md)
