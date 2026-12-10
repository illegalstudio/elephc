---
title: "pg_update()"
description: "Updates rows matching the supplied conditions."
---

## pg_update()

```php
function pg_update(PgSql\Connection $connection, string $table_name, array $values, array $conditions, int $flags = PGSQL_DML_EXEC): string|bool
```

Updates rows matching the supplied conditions.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$table_name` (`string`)
- `$values` (`array`)
- `$conditions` (`array`)
- `$flags` (`int`), default `PGSQL_DML_EXEC`, optional

**Returns**: `string|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_update` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_update.md).
