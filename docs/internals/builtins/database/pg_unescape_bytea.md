---
title: "pg_unescape_bytea() - internals"
description: "Compiler internals for pg_unescape_bytea(): lowering path, type checks, and runtime helpers."
---

## `pg_unescape_bytea()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/relational.rs`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/relational.rs) (`pg_unescape_bytea`)
- **Function symbol**: `pg_unescape_bytea()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_unescape_bytea(string $string): string
```

## What the type checker enforces

- **Arity**: takes exactly 1 argument.

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_unescape_bytea.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_unescape_bytea.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_unescape_bytea()`](../../../php/builtins/database/pg_unescape_bytea.md)
