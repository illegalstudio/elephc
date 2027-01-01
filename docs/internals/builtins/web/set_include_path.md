---
title: "set_include_path() - internals"
description: "Compiler internals for set_include_path(): lowering path, type checks, and runtime helpers."
---

## `set_include_path()` - internals

## Where it lives

- **Signature**: [`src/builtins/system/set_include_path.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/system/set_include_path.rs)
- **Lowering**: [`src/builtins/semantics.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/semantics.rs) (`lower_registry_call`)
- **Function symbol**: `lower_registry_call()`


### Lowering notes

- Uses the `runtime_call` strategy from the single-source builtin descriptor.
- Emits the typed EIR target `runtime.set_include_path` through `BuiltinLoweringContext`.
- The backend resolves that typed target through `src/codegen/lower_inst/runtime_calls.rs`; PHP builtin names do not participate in dispatch.

## Semantic descriptor

- **Target strategy**: `runtime_call`
- **Validation**: `signature`
- **Result type source**: `declared`
- **Result ownership**: `fresh`
- **Effects**: `static (6 declared effects)`
- **Requirements**: `static (0 requirements)`
- **Callable policy**: `dynamic_target`
- **Target support**: `macos-aarch64`, `ios-arm64`, `ios-sim-arm64`, `linux-aarch64`, `linux-x86_64`

## EIR and runtime boundary

- **Typed EIR target**: `runtime.set_include_path`
- **Backend boundary**: `src/codegen/lower_inst/runtime_calls.rs` resolves the typed target without PHP-name dispatch.

## Signature summary

```php
function set_include_path(string $include_path): string|false
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

Eval runs the same compiled runtime routine as AOT code. The eval host registers the builtin's callable wrapper in the native-function catalog ([`src/codegen/lower_inst/builtins/eval/runtime_bridge.rs`](https://github.com/illegalstudio/elephc/blob/main/src/codegen/lower_inst/builtins/eval/runtime_bridge.rs)); there is no `eval_builtin!` binding, and the parameters eval binds are those of the builtin's callable form.

## Cross-references

- [User reference for `set_include_path()`](../../../php/builtins/web/set_include_path.md)
