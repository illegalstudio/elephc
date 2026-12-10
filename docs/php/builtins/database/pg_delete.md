---
title: "pg_delete()"
description: "Deletes rows matching the supplied column values."
---

## pg_delete()

```php
function pg_delete(PgSql\Connection $connection, string $table_name, array $conditions, int $flags = PGSQL_DML_EXEC): string|bool
```

Deletes rows matching the supplied column values.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$table_name` (`string`)
- `$conditions` (`array`)
- `$flags` (`int`), default `PGSQL_DML_EXEC`, optional

**Returns**: `string|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_delete` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_delete.md).
