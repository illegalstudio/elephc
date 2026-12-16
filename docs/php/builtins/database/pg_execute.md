---
title: "pg_execute()"
description: "Executes a prepared statement."
---

## pg_execute()

```php
function pg_execute($connection, $statement_name, array $params = UNKNOWN): PgSql\Result|false
```

Executes a prepared statement.

**Parameters**:
- `$connection`
- `$statement_name`
- `$params` (`array`), default `UNKNOWN`, optional

**Returns**: `PgSql\Result|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_execute` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_execute.md).
