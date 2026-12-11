---
title: "array_intersect_ukey() - internals"
description: "Compiler internals for array_intersect_ukey(): lowering path, type checks, and runtime helpers."
---

## `array_intersect_ukey()` - internals

## Where it lives

- **Signature**: [`src/builtins/array/array_intersect_ukey.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/array/array_intersect_ukey.rs)
- **Lowering**: [`src/builtins/semantics.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/semantics.rs) (`lower_registry_call`)
- **Function symbol**: `lower_registry_call()`


### Lowering notes

- Uses the `runtime_call` strategy from the single-source builtin descriptor.
- Emits the typed EIR target `runtime.array_intersect_ukey` through `BuiltinLoweringContext`.
- The backend resolves that typed target through `src/codegen/lower_inst/runtime_calls.rs`; PHP builtin names do not participate in dispatch.

## Semantic descriptor

- **Target strategy**: `runtime_call`
- **Validation**: `checker_hook`
- **Result type source**: `shared`
- **Result ownership**: `fresh`
- **Effects**: `static (18 declared effects)`
- **Requirements**: `static (0 requirements)`
- **Callable policy**: `static_only`
- **Target support**: `macos-aarch64`, `ios-arm64`, `ios-sim-arm64`, `linux-aarch64`, `linux-x86_64`

## EIR and runtime boundary

- **Typed EIR target**: `runtime.array_intersect_ukey`
- **Backend boundary**: `src/codegen/lower_inst/runtime_calls.rs` resolves the typed target without PHP-name dispatch.

## Signature summary

```php
function array_intersect_ukey(mixed $array, mixed $array2, mixed $key_compare_func): array
```

## What the type checker enforces

- **Arity**: takes exactly 3 arguments.

## Eval interpreter (magician)

Eval runs the same compiled runtime routine as AOT code. The eval host registers the builtin's callable wrapper in the native-function catalog ([`src/codegen/lower_inst/builtins/eval/runtime_bridge.rs`](https://github.com/illegalstudio/elephc/blob/main/src/codegen/lower_inst/builtins/eval/runtime_bridge.rs)); there is no `eval_builtin!` binding, and the parameters eval binds are those of the builtin's callable form.

## Cross-references

- [User reference for `array_intersect_ukey()`](../../../php/builtins/array/array_intersect_ukey.md)
