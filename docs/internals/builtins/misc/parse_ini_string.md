---
title: "parse_ini_string() - internals"
description: "Compiler internals for parse_ini_string(): lowering path, type checks, and runtime helpers."
---

## `parse_ini_string()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_data.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_data.rs)
- **Lowering**: [`src/parse_ini_prelude.rs`](https://github.com/illegalstudio/elephc/blob/main/src/parse_ini_prelude.rs) (`parse_ini_string`)
- **Function symbol**: `parse_ini_string()`


### Lowering notes

- Implemented by the compiler-injected parse_ini prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function parse_ini_string(string $ini_string, bool $process_sections = false, int $scanner_mode = INI_SCANNER_NORMAL): array|false
```

## What the type checker enforces

- **Arity**: takes 1–3 arguments (2 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/filesystem/parse_ini_string.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/filesystem/parse_ini_string.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `parse_ini_string()`](../../../php/builtins/misc/parse_ini_string.md)
