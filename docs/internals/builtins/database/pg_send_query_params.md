---
title: "pg_send_query_params() - internals"
description: "Compiler internals for pg_send_query_params(): lowering path, type checks, and runtime helpers."
---

## `pg_send_query_params()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/advanced_async.php`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/advanced_async.php) (`pg_send_query_params`)
- **Function symbol**: `pg_send_query_params()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_send_query_params(PgSql\Connection $connection, string $query, array $params): int|bool
```

## What the type checker enforces

- **Arity**: takes exactly 3 arguments.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_send_query_params.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_send_query_params.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_send_query_params()`](../../../php/builtins/database/pg_send_query_params.md)
