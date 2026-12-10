---
title: "pg_set_client_encoding() - internals"
description: "Compiler internals for pg_set_client_encoding(): lowering path, type checks, and runtime helpers."
---

## `pg_set_client_encoding()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/metadata.rs`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/metadata.rs) (`pg_set_client_encoding`)
- **Function symbol**: `pg_set_client_encoding()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_set_client_encoding($connection, string $encoding = UNKNOWN): int
```

## What the type checker enforces

- **Arity**: takes 1–2 arguments (1 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_set_client_encoding.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_set_client_encoding.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_set_client_encoding()`](../../../php/builtins/database/pg_set_client_encoding.md)
