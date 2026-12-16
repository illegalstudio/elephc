---
title: "pg_query()"
description: "Executes a SQL command and returns its buffered result."
---

## pg_query()

```php
function pg_query($connection, string $query = UNKNOWN): PgSql\Result|false
```

Executes a SQL command and returns its buffered result.

**Parameters**:
- `$connection`
- `$query` (`string`), default `UNKNOWN`, optional

**Returns**: `PgSql\Result|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_query` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_query.md).
