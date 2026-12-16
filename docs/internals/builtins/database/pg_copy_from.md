---
title: "pg_copy_from() - internals"
description: "Compiler internals for pg_copy_from(): lowering path, type checks, and runtime helpers."
---

## `pg_copy_from()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/advanced_copy.php`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/advanced_copy.php) (`pg_copy_from`)
- **Function symbol**: `pg_copy_from()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_copy_from(PgSql\Connection $connection, string $table_name, Traversable|array $rows, string $separator = "\t", string $null_as = '\\\\N'): bool
```

## What the type checker enforces

- **Arity**: takes 3–5 arguments (2 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_copy_from.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_copy_from.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_copy_from()`](../../../php/builtins/database/pg_copy_from.md)
