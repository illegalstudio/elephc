---
title: "pg_field_name() - internals"
description: "Compiler internals for pg_field_name(): lowering path, type checks, and runtime helpers."
---

## `pg_field_name()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/metadata.rs`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/metadata.rs) (`pg_field_name`)
- **Function symbol**: `pg_field_name()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_field_name(PgSql\Result $result, int $field): string
```

## What the type checker enforces

- **Arity**: takes exactly 2 arguments.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_field_name.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_field_name.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_field_name()`](../../../php/builtins/database/pg_field_name.md)
