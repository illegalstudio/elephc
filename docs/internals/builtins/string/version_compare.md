---
title: "version_compare() - internals"
description: "Compiler internals for version_compare(): lowering path, type checks, and runtime helpers."
---

## `version_compare()` - internals

## Where it lives

- **Signature**: [`src/builtins/string/version_compare.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/string/version_compare.rs)
- **Lowering**: [`src/builtins/semantics.rs`](https://github.com/illegalstudio/elephc/blob/main/src/builtins/semantics.rs) (`lower_registry_call`)
- **Function symbol**: `lower_registry_call()`


### Lowering notes

- Uses the `runtime_call` strategy from the single-source builtin descriptor.
- Emits the typed EIR target `runtime.version_compare` through `BuiltinLoweringContext`.
- The backend resolves that typed target through `src/codegen/lower_inst/runtime_calls.rs`; PHP builtin names do not participate in dispatch.

## Semantic descriptor

- **Target strategy**: `runtime_call`
- **Validation**: `signature`
- **Result type source**: `declared`
- **Result ownership**: `fresh`
- **Effects**: `static (1 declared effects)`
- **Requirements**: `static (0 requirements)`
- **Callable policy**: `static_only`
- **Target support**: `macos-aarch64`, `ios-arm64`, `ios-sim-arm64`, `linux-aarch64`, `linux-x86_64`

## EIR and runtime boundary

- **Typed EIR target**: `runtime.version_compare`
- **Backend boundary**: `src/codegen/lower_inst/runtime_calls.rs` resolves the typed target without PHP-name dispatch.

## Signature summary

```php
function version_compare(string $version1, string $version2, ?string $operator = null): int|bool
```

## What the type checker enforces

- **Arity**: takes 2–3 arguments (1 optional).

## Eval interpreter (magician)

Eval runs the same compiled runtime routine as AOT code. The eval host registers the builtin's callable wrapper in the native-function catalog ([`src/codegen/lower_inst/builtins/eval/runtime_bridge.rs`](https://github.com/illegalstudio/elephc/blob/main/src/codegen/lower_inst/builtins/eval/runtime_bridge.rs)); there is no `eval_builtin!` binding, and the parameters eval binds are those of the builtin's callable form.

## Cross-references

- [User reference for `version_compare()`](../../../php/builtins/string/version_compare.md)
