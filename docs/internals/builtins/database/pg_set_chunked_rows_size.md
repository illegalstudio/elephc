---
title: "pg_set_chunked_rows_size() - internals"
description: "Compiler internals for pg_set_chunked_rows_size(): lowering path, type checks, and runtime helpers."
---

## `pg_set_chunked_rows_size()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/advanced_async.php`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/advanced_async.php) (`pg_set_chunked_rows_size`)
- **Function symbol**: `pg_set_chunked_rows_size()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_set_chunked_rows_size(PgSql\Connection $connection, int $size): bool
```

## What the type checker enforces

- **Arity**: takes exactly 2 arguments.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_set_chunked_rows_size.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_set_chunked_rows_size.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_set_chunked_rows_size()`](../../../php/builtins/database/pg_set_chunked_rows_size.md)
