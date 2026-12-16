---
title: "pg_put_copy_end() - internals"
description: "Compiler internals for pg_put_copy_end(): lowering path, type checks, and runtime helpers."
---

## `pg_put_copy_end()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/advanced_copy.php`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/advanced_copy.php) (`pg_put_copy_end`)
- **Function symbol**: `pg_put_copy_end()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_put_copy_end(PgSql\Connection $connection, ?string $error = null): int
```

## What the type checker enforces

- **Arity**: takes 1–2 arguments (1 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_put_copy_end.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_put_copy_end.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_put_copy_end()`](../../../php/builtins/database/pg_put_copy_end.md)
