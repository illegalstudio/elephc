---
title: "pg_escape_bytea() - internals"
description: "Compiler internals for pg_escape_bytea(): lowering path, type checks, and runtime helpers."
---

## `pg_escape_bytea()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/relational.rs`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/relational.rs) (`pg_escape_bytea`)
- **Function symbol**: `pg_escape_bytea()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_escape_bytea($connection, string $string = UNKNOWN): string
```

## What the type checker enforces

- **Arity**: takes 1–2 arguments (1 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_escape_bytea.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_escape_bytea.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_escape_bytea()`](../../../php/builtins/database/pg_escape_bytea.md)
