---
title: "pg_convert()"
description: "Converts column values using the table's PostgreSQL types."
---

## pg_convert()

```php
function pg_convert(PgSql\Connection $connection, string $table_name, array $values, int $flags = 0): array|false
```

Converts column values using the table's PostgreSQL types.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$table_name` (`string`)
- `$values` (`array`)
- `$flags` (`int`), default `0`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_convert` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_convert.md).
