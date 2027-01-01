---
title: "ini_parse_quantity() - internals"
description: "Compiler internals for ini_parse_quantity(): lowering path, type checks, and runtime helpers."
---

## `ini_parse_quantity()` - internals

## Where it lives

- **Signature**: [`src/builtins/system/ini_parse_quantity.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/system/ini_parse_quantity.rs)
- **Lowering**: [`src/builtins/semantics.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/semantics.rs) (`lower_registry_call`)
- **Function symbol**: `lower_registry_call()`


### Lowering notes

- Uses the `runtime_call` strategy from the single-source builtin descriptor.
- Emits the typed EIR target `runtime.ini_parse_quantity` through `BuiltinLoweringContext`.
- The backend resolves that typed target through `src/codegen/lower_inst/runtime_calls.rs`; PHP builtin names do not participate in dispatch.

## Semantic descriptor

- **Target strategy**: `runtime_call`
- **Validation**: `signature`
- **Result type source**: `declared`
- **Result ownership**: `non_heap`
- **Effects**: `static (17 declared effects)`
- **Requirements**: `static (0 requirements)`
- **Callable policy**: `dynamic_target`
- **Target support**: `macos-aarch64`, `ios-arm64`, `ios-sim-arm64`, `linux-aarch64`, `linux-x86_64`

## EIR and runtime boundary

- **Typed EIR target**: `runtime.ini_parse_quantity`
- **Backend boundary**: `src/codegen/lower_inst/runtime_calls.rs` resolves the typed target without PHP-name dispatch.

## Signature summary

```php
function ini_parse_quantity(string $shorthand): int
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

Eval runs the same compiled runtime routine as AOT code. The eval host registers the builtin's callable wrapper in the native-function catalog ([`src/codegen/lower_inst/builtins/eval/runtime_bridge.rs`](https://github.com/illegalstudio/elephc/blob/main/src/codegen/lower_inst/builtins/eval/runtime_bridge.rs)); there is no `eval_builtin!` binding, and the parameters eval binds are those of the builtin's callable form.

## Cross-references

- [User reference for `ini_parse_quantity()`](../../../php/builtins/web/ini_parse_quantity.md)
