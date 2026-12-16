---
title: "pg_insert()"
description: "Inserts a row from an associative array of column values."
---

## pg_insert()

```php
function pg_insert(PgSql\Connection $connection, string $table_name, array $values, int $flags = PGSQL_DML_EXEC): PgSql\Result|string|bool
```

Inserts a row from an associative array of column values.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$table_name` (`string`)
- `$values` (`array`)
- `$flags` (`int`), default `PGSQL_DML_EXEC`, optional

**Returns**: `PgSql\Result|string|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_insert` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_insert.md).
