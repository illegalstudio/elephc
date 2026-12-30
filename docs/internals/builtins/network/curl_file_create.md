---
title: "curl_file_create() - internals"
description: "Compiler internals for curl_file_create(): lowering path, type checks, and runtime helpers."
---

## `curl_file_create()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_curl.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_curl.rs)
- **Lowering**: [`src/curl_prelude/build.rs`](https://github.com/illegalstudio/elephc/blob/main/src/curl_prelude/build.rs) (`curl_file_create`)
- **Function symbol**: `curl_file_create()`


### Lowering notes

- Implemented by the compiler-injected curl prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function curl_file_create(string $filename, ?string $mime_type = null, ?string $posted_filename = null): CURLFile
```

## What the type checker enforces

- **Arity**: takes 1–3 arguments (2 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/curl/curl_file_create.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/curl/curl_file_create.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `curl_file_create()`](../../../php/builtins/network/curl_file_create.md)
