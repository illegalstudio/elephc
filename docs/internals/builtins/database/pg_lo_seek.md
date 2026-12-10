---
title: "pg_lo_seek() - internals"
description: "Compiler internals for pg_lo_seek(): lowering path, type checks, and runtime helpers."
---

## `pg_lo_seek()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/advanced_lob.php`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/advanced_lob.php) (`pg_lo_seek`)
- **Function symbol**: `pg_lo_seek()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_lo_seek(PgSql\Lob $lob, int $offset, int $whence = SEEK_CUR): bool
```

## What the type checker enforces

- **Arity**: takes 2–3 arguments (1 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_lo_seek.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_lo_seek.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_lo_seek()`](../../../php/builtins/database/pg_lo_seek.md)
