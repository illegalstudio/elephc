---
title: "pg_escape_literal() - internals"
description: "Compiler internals for pg_escape_literal(): lowering path, type checks, and runtime helpers."
---

## `pg_escape_literal()` - internals

## Where it lives

- **Signature**: [`crates/elephc-builtin-contract/src/catalog_pgsql.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-builtin-contract/src/catalog_pgsql.rs)
- **Lowering**: [`src/pgsql_prelude/relational.rs`](https://github.com/illegalstudio/elephc/blob/main/src/pgsql_prelude/relational.rs) (`pg_escape_literal`)
- **Function symbol**: `pg_escape_literal()`


### Lowering notes

- Implemented by the compiler-injected pgsql prelude.

## Semantic descriptor

Shared contract implemented by an injected elephc-PHP prelude.

## EIR and runtime boundary

_Implemented by an injected elephc-PHP prelude._

## Signature summary

```php
function pg_escape_literal($connection, string $string = UNKNOWN): string|false
```

## What the type checker enforces

- **Arity**: takes 1–2 arguments (1 optional).

## Eval interpreter (magician)

- **Declaration**: [`crates/elephc-magician/src/interpreter/builtins/pgsql/pg_escape_literal.rs`](https://github.com/illegalstudio/elephc/blob/main/crates/elephc-magician/src/interpreter/builtins/pgsql/pg_escape_literal.rs) (`eval_builtin!`)
- **Execution**: Magician interpreter adapter.
- **Adapter reason**: `dynamic-language-surface`.
- **Dispatch hooks**: `direct`, `values`

## Cross-references

- [User reference for `pg_escape_literal()`](../../../php/builtins/database/pg_escape_literal.md)
