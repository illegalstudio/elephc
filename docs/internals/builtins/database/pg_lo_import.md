---
title: "pg_lo_import() - internals"
description: "Compiler internals for pg_lo_import(): lowering path, type checks, and runtime helpers."
---

## `pg_lo_import()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/advanced_lob.php`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/advanced_lob.php) (`pg_lo_import`)
- **Function symbol**: `pg_lo_import()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_lo_import($connection, $filename = UNKNOWN, $oid = UNKNOWN): string|int|false
```

## What the type checker enforces

- **Arity**: takes 1–3 arguments (2 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_lo_import.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_lo_import.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_lo_import()`](../../../php/builtins/database/pg_lo_import.md)
