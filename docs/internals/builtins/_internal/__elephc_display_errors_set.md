---
title: "__elephc_display_errors_set() - internals"
description: "Compiler internals for __elephc_display_errors_set(): lowering path, type checks, and runtime helpers."
---

## `__elephc_display_errors_set()` - internals

## Where it lives

- **Signature**: [`src/builtins/system/__elephc_display_errors_set.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/system/__elephc_display_errors_set.rs)
- **Lowering**: [`src/builtins/semantics.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/semantics.rs) (`lower_registry_call`)
- **Function symbol**: `lower_registry_call()`


### Lowering notes

- Internal installer used by the Core INI ini_set() and ini_restore() wrapper.
- Installs php's display_errors mode (0 off, 1 stdout, 2 stderr) in the runtime diagnostic writer and answers the previous mode.
- Uses the `runtime_call` strategy from the single-source builtin descriptor.
- Emits the typed EIR target `runtime.__elephc_display_errors_set` through `BuiltinLoweringContext`.
- The backend resolves that typed target through `src/codegen/lower_inst/runtime_calls.rs`; PHP builtin names do not participate in dispatch.

## Semantic descriptor

- **Target strategy**: `runtime_call`
- **Validation**: `signature`
- **Result type source**: `declared`
- **Result ownership**: `may_alias_arguments`
- **Effects**: `static (2 declared effects)`
- **Requirements**: `static (0 requirements)`
- **Callable policy**: `static_only`
- **Target support**: `macos-aarch64`, `ios-arm64`, `ios-sim-arm64`, `linux-aarch64`, `linux-x86_64`

## EIR and runtime boundary

- **Typed EIR target**: `runtime.__elephc_display_errors_set`
- **Backend boundary**: `src/codegen/lower_inst/runtime_calls.rs` resolves the typed target without PHP-name dispatch.

## Signature summary

```php
function __elephc_display_errors_set(int $mode): int
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

_Not callable from eval'd code - the magician interpreter has no entry for this builtin._

## Cross-references

- _No user-facing reference - this is a compiler internal helper._
