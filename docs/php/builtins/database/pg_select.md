---
title: "pg_select()"
description: "Selects rows matching the supplied column values."
---

## pg_select()

```php
function pg_select(PgSql\Connection $connection, string $table_name, array $conditions = [], int $flags = PGSQL_DML_EXEC, int $mode = PGSQL_ASSOC): array|string|false
```

Selects rows matching the supplied column values.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$table_name` (`string`)
- `$conditions` (`array`), default `[]`, optional
- `$flags` (`int`), default `PGSQL_DML_EXEC`, optional
- `$mode` (`int`), default `PGSQL_ASSOC`, optional

**Returns**: `array|string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_select` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_select.md).
